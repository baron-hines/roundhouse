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

use mongoid_documents::{mongo_gem, on_cruby_in, on_spin, spinel_mongo, tiny_mongoid, unsaved_only};
use roundhouse::project::BuildTarget;

const TARGETS: [BuildTarget; 3] = [BuildTarget::Ruby, BuildTarget::Jruby, BuildTarget::Spinel];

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
fn no_tree_has_a_sql_database() {
    for target in TARGETS {
        // A SQL app's become db/seed.sql too.
        let (tree, _) = tiny_mongoid().write("db/seeds.rb", "Shipment.create!(name: \"boxcar\")\n").emit(target);
        let files = files(&tree);
        let sql = |path: &str| {
            let name = path.rsplit('/').next().unwrap();
            ["sqlite", "db_cruby", "db_jruby", "db_pg", "pg_driver", "pg_errors"].iter().any(|sql| name.starts_with(sql))
                || matches!(path, "db/seed.sql" | "Gemfile.lock")
                // The tests of the SQL runtime.
                || name.starts_with("temporal_bind")
                || name.starts_with("statement_cache")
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
    for target in [BuildTarget::Ruby, BuildTarget::Jruby] {
        let (tree, _) = tiny_mongoid().emit(target);
        let ruby = files(&tree);
        let gems: Vec<&str> = text(&ruby, "Gemfile").lines().filter(|line| line.trim_start().starts_with("gem ")).collect();
        assert!(gems.contains(&"gem \"mongo\", \"2.26.0\""), "{target:?}: {gems:?}");
        // Its ActiveSupport would meet the tree's own.
        assert!(!gems.iter().any(|gem| gem.contains("mongoid")), "{target:?}: {gems:?}");
    }

    let (tree, _) = tiny_mongoid().emit(BuildTarget::Spinel);
    let manifest = std::fs::read_to_string(tree.join("spin.toml")).expect("spin.toml");
    let (_, dependencies) = manifest.split_once("\n[dependencies]\n").expect("a table of dependencies");
    // The driver the runs below, and CI's, compile with.
    let ci = include_str!("../.forgejo/workflows/mongoid.yml");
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
        assert_eq!(config.contains("Mongo::Logger.logger = ::Logger.new($stderr, level: ::Logger::WARN)"), target != BuildTarget::Spinel, "{config}");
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

/// Puma's hooks as Puma runs them: the master closes its client before it forks, and a worker opens its own as it boots.
#[test]
fn puma_gives_each_worker_a_client() {
    let (tree, _) = tiny_mongoid().emit(BuildTarget::Ruby);
    let program = r##"
HOOKS = Hash.new { |hooks, name| hooks[name] = [] }
class Dsl
  def method_missing(name, *, &block) = block ? HOOKS[name] << block : nil
end
module Rails; def self.env = "production"; end
module Mongoid; module Store; def self.close = puts("  closed"); end; end
module MongoidConfig; def self.configure(env) = puts("  configured for " + env); end
Dsl.new.instance_eval(File.read("config/puma.rb"), "config/puma.rb")
[:before_fork, :before_worker_boot, :before_worker_shutdown].each { |name| puts name; HOOKS[name].each(&:call) }
"##;
    let cluster = ruby_in(&tree, program, &[("WEB_CONCURRENCY", "2")]);
    assert_eq!(cluster, "before_fork\n  closed\nbefore_worker_boot\n  configured for production\nbefore_worker_shutdown\n");
    // One process serves with the client that boot.rb opened.
    let single = ruby_in(&tree, program, &[("WEB_CONCURRENCY", "0")]);
    assert!(!single.contains("closed"), "{single}");
}

/// What `ruby` prints for `program` in `tree`, which has to end well.
fn ruby_in(tree: &Path, program: &str, env: &[(&str, &str)]) -> String {
    let out = std::process::Command::new("ruby").args(["-e", program]).envs(env.iter().copied()).current_dir(tree).output().expect("ruby");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// The URI that the emitted config/mongoid.rb gives the store in production, or the error it boots with. The store and
/// the driver are stand-ins, so any URI will do.
fn configured(yml: &str, target: BuildTarget, env: &[(&str, &str)]) -> String {
    let (tree, errors) = tiny_mongoid().write("config/mongoid.yml", yml).emit(target);
    unsaved_only(&errors);
    let store = "module Mongoid\n  module Store\n    def self.configure(uri) = puts(uri)\n  end\nend\nmodule Mongo\n  module Logger\n    class << self\n      attr_accessor :logger\n    end\n  end\nend\n";
    std::fs::write(tree.join("runtime/mongoid/store.rb"), store).unwrap();
    let program = "require 'logger'; require './config/mongoid'; begin; MongoidConfig.configure('production'); rescue => e; puts e.message; end";
    ruby_in(&tree, program, env).trim_end().to_string()
}

fn default_client(settings: &str) -> String {
    format!("production:\n  clients:\n    default:\n{settings}")
}

/// Mongoid takes any of these for what it is; in a URI some have a meaning of their own.
#[test]
fn hosts_and_a_database_become_a_uri() {
    let hosts = "      hosts:\n        - <%= ENV.fetch('MONGO_HOST') %>:27017\n        - db2\n";
    let written = default_client(&format!("{hosts}      database: 'a%b?c#d/e:f@g'\n      options:\n        max_pool_size: 3\n"));
    let variable = default_client(&format!("{hosts}      database: x_<%= ENV['NAME'] %>\n"));
    for target in TARGETS {
        // The Spinel tree's driver has one connection, and says nothing of a pool.
        let pool = if target != BuildTarget::Spinel { "?maxPoolSize=3" } else { "" };
        assert_eq!(configured(&written, target, &[("MONGO_HOST", "db1")]), format!("mongodb://db1:27017,db2/a%25b%3Fc%23d%2Fe%3Af%40g{pool}"), "{target:?}");
        let read = configured(&variable, target, &[("MONGO_HOST", "db1"), ("NAME", "a%b?c#d/e:f@g")]);
        assert_eq!(read, "mongodb://db1:27017,db2/x_a%25b%3Fc%23d%2Fe%3Af%40g", "{target:?}");
    }
}

/// With no name, the driver would use the `admin` database.
#[test]
fn a_database_with_no_name_is_an_error_at_boot() {
    const EMPTY: &str = "config/mongoid.yml: `clients.default.database` is empty: is its environment variable set?";
    for target in TARGETS {
        for database in ["<%= ENV['NAME'] %>", "\"<%= ENV['NAME'] %>\"", "<%= ENV.fetch('NAME', '') %>", "'<%= ENV.fetch('NAME', '') %>'"] {
            let yml = default_client(&format!("      hosts: [db]\n      database: {database}\n"));
            for env in [&[][..], &[("NAME", "")], &[("NAME", " ")]] {
                // `fetch` with its variable set to a blank gives the blank.
                assert_eq!(configured(&yml, target, env), EMPTY, "{target:?}: {database} {env:?}");
            }
            assert_eq!(configured(&yml, target, &[("NAME", "app")]), "mongodb://db/app", "{target:?}: {database}");
        }
    }
}

/// A host from a variable is held to what one written out is.
#[test]
fn a_host_from_a_variable_is_only_a_host() {
    let yml = default_client("      hosts: [\"<%= ENV['MONGO_HOST'] %>\"]\n      database: app\n");
    for target in TARGETS {
        for host in ["", "s3cret:p@db", "db/s3cret", "db?s3cret=1", "db#s3cret", "db,s3cret", "s3cret%31", "s3cret:"] {
            let said = configured(&yml, target, &[("MONGO_HOST", host)]);
            assert_eq!(said, "config/mongoid.yml: `clients.default.hosts` has a host that is not a name or an address, with or without a port", "{host}");
        }
        for host in ["db", "db:27018", "[::1]:27018"] {
            assert_eq!(configured(&yml, target, &[("MONGO_HOST", host)]), format!("mongodb://{host}/app"));
        }
    }
}

/// What spinel-mongo would skip or can't do is an error on Spinel, for a URI written out when the tree is made and for
/// one from a variable when it boots. On Ruby the gem does each.
#[test]
fn the_spinel_target_refuses_what_its_driver_does_not_do() {
    let written = |uri: &str| default_client(&format!("      uri: {uri}\n"));
    let variable = written("<%= ENV['MONGODB_URI'] %>");
    for (uri, named) in [
        ("mongodb://db/app?tlsCAFile=s3cret", "`tlsCAFile`"),
        ("mongodb://db/app?tlsCertificateKeyFile=s3cret", "`tlsCertificateKeyFile`"),
        ("mongodb://db/app?srvMaxHosts=2", "`srvMaxHosts`"),
        ("mongodb://db/app?appName=a&readPreference=secondary", "`readPreference`"),
        ("mongodb://db/app?w=s3cret", "`w`"),
        ("mongodb://db/app?readConcernLevel=majority", "`readConcernLevel`"),
        ("mongodb://db/app?journal=true", "`journal`"),
        ("mongodb://db/app?compressors=zlib", "`compressors`"),
        ("mongodb://db/app?authMechanism=PLAIN", "`authMechanism`"),
        ("mongodb://db/app?loadBalanced=true", "`loadBalanced`"),
        ("mongodb://db/app?s3cret=1", "an option that is none of the driver's"),
    ] {
        let (_, errors) = tiny_mongoid().write("config/mongoid.yml", &written(uri)).emit(BuildTarget::Spinel);
        let found: Vec<_> = errors.iter().filter(|e| e.contains("Mongoid configuration not supported (spinel)")).collect();
        assert!(found.len() == 1 && found[0].contains(named) && !found[0].contains("s3cret"), "{uri}: {errors:#?}");
        let said = configured(&variable, BuildTarget::Spinel, &[("MONGODB_URI", uri)]);
        assert!(said.starts_with("The MongoDB URI") && said.contains(named) && !said.contains("s3cret"), "{uri}: {said}");

        assert_eq!(configured(&written(uri), BuildTarget::Ruby, &[]), uri);
        assert_eq!(configured(&variable, BuildTarget::Ruby, &[("MONGODB_URI", uri)]), uri);
    }
    // One that asks for TLS in the file is built with it; in a variable, it is too late.
    for (uri, named) in [
        ("mongodb+srv://u:s3cret@db.example.net/app", "is mongodb+srv://"),
        ("mongodb://u:s3cret@db/app?tls=true", "has `tls`"),
        ("mongodb://u:s3cret@db/app?SSL=true", "has `ssl`"),
    ] {
        let said = configured(&variable, BuildTarget::Spinel, &[("MONGODB_URI", uri)]);
        assert!(said.contains(named) && said.contains("put `ssl: true` in") && !said.contains("s3cret"), "{uri}: {said}");
        for (yml, tls) in [(&written(uri), true), (&variable, false)] {
            let (tree, errors) = tiny_mongoid().write("config/mongoid.yml", yml).emit(BuildTarget::Spinel);
            unsaved_only(&errors);
            let config = std::fs::read_to_string(tree.join("config/mongoid.rb")).unwrap();
            assert_eq!(config.lines().any(|l| l == "require \"mongo/tls\""), tls, "{uri}: {config}");
            assert!(config.contains(&format!("MongoidSpinelUri.check(uri, {tls})")), "{uri}: {config}");
        }
    }
    let kept = "mongodb://u:p@a,b:1/app?replicaSet=rs&authSource=admin&tls=false&readPreference=primary&authMechanism=SCRAM-SHA-256&connectTimeoutMS=1&maxPoolSize=5";
    for (yml, env) in [(written(kept), &[][..]), (variable, &[("MONGODB_URI", kept)])] {
        assert_eq!(configured(&yml, BuildTarget::Spinel, env), kept);
    }
    // Only a warning, as one connection is still right.
    let warnings = tiny_mongoid().write("config/mongoid.yml", &written(kept)).emit_warnings(BuildTarget::Spinel);
    let pool: Vec<_> = warnings.iter().filter(|d| d.message.contains("Mongoid configuration")).collect();
    assert!(pool.len() == 1 && pool[0].message.contains("`maxPoolSize`"), "{pool:?}");
}

/// The options `MongoidSpinelUri` lets through are the ones the driver the tree names reads and acts on.
#[test]
fn the_options_let_through_are_the_drivers() {
    let test = "the_options_let_through_are_the_drivers";
    let (tree, _) = tiny_mongoid().emit(BuildTarget::Spinel);
    let Some(driver) = spinel_mongo(test, &tree) else { return };
    let uri = std::fs::read_to_string(driver.join("mongo/uri.rb")).expect("the driver's uri.rb");
    let read: BTreeSet<&str> = uri.split("name == \"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
    let list = |name: &str| ruby_in(&tree, &format!("require './runtime/mongoid/spinel_uri'; puts MongoidSpinelUri::{name}.map(&:downcase)"), &[]);
    let lists = [list("ACTED_ON"), list("TLS"), list("SRV"), list("SKIPPED")];
    let ours = |i: usize| lists[i].lines().collect::<BTreeSet<_>>();
    // The driver reads a client's certificate to refuse it when it connects; the tree does as it boots.
    assert!(ours(3).contains("tlscertificatekeyfile"));
    assert_eq!(read, (0..3).flat_map(ours).chain(["tlscertificatekeyfile"]).collect());
    if !mongo_gem(test) {
        return;
    }
    let gem = ruby_in(&tree, "require 'mongo'; puts Mongo::URI::OptionsMapper::URI_OPTION_MAP.keys", &[]);
    let known: BTreeSet<&str> = (0..4).flat_map(ours).collect();
    assert_eq!(gem.lines().collect::<BTreeSet<_>>(), known);
}

/// A setting that no tree honors is an error by its name, and the password beside it is in none of them.
#[test]
fn a_setting_that_is_not_read_is_an_error() {
    let yml = concat!(
        "production:\n  clients:\n    default:\n      uri: mongodb://admin:s3cret@db/app\n",
        "      options:\n        ssl_cert: s3cret\n    reports:\n      uri: mongodb://admin:s3cret@db/reports\n",
    );
    for target in TARGETS {
        let (tree, errors) = tiny_mongoid().write("config/mongoid.yml", yml).emit(target);
        for named in ["`clients.default.options.ssl_cert`", "`clients.reports`"] {
            let found = errors.iter().filter(|e| e.contains("Mongoid configuration not supported") && e.contains(named)).count();
            assert_eq!(found, 1, "{target:?}: {named}: {errors:#?}");
        }
        assert!(!errors.iter().any(|e| e.contains("s3cret")), "{errors:#?}");
        let config = std::fs::read_to_string(tree.join("config/mongoid.rb")).unwrap();
        assert!(!config.contains("mongodb://"), "a client without its options: {config}");
    }
}

/// solid_cable keeps its messages in a SQL database, which this tree has not.
#[test]
fn solid_cable_is_an_error() {
    for target in TARGETS {
        let app = tiny_mongoid()
            .write("config/cable.yml", "production:\n  adapter: solid_cable\n")
            .write("config/database.yml", "production:\n  adapter: sqlite3\n  database: storage/production.sqlite3\n");
        let (_, errors) = app.emit(target);
        assert_eq!(errors.iter().filter(|e| e.contains("solid_cable beside Mongoid not supported")).count(), 1, "{target:?}: {errors:#?}");
    }
}

/// A client that is replaced or closed leaves no connections behind, and none is closed twice.
#[test]
fn the_store_closes_the_client_it_had() {
    let (tree, _) = tiny_mongoid().emit(BuildTarget::Ruby);
    let driver = "module MongoDriver\n  def self.open(uri, _options) = uri.empty? ? raise(\"refused\") : uri.tap { puts \"open \" + uri }\n  def self.close(client) = puts(\"close \" + client)\nend\n";
    std::fs::write(tree.join("runtime/mongo_driver.rb"), driver).unwrap();
    let program = r##"
require "./runtime/mongoid/store"
Mongoid::Store.configure("a")
begin
  Mongoid::Store.configure("")
rescue => e
  puts e.message
end
Mongoid::Store.configure("b")
2.times { Mongoid::Store.close }
Mongoid::Store.configure("c")
"##;
    assert_eq!(ruby_in(&tree, program, &[]), "open a\nrefused\nopen b\nclose a\nclose b\nopen c\n");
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
puts "without foreign keys: " + Db.without_foreign_keys { "yes" }
ran = "no"
sql = Db.capture_sql { ran = "yes" }
puts "captured: " + ran + ", " + sql.length.to_s + " statements"
puts "adapter: " + Db.adapter_name + ", file " + Db.database_path.inspect
puts refused { Db.exec("SELECT 1") }
puts refused { ActiveRecord.adapter.select_rows("SELECT 1") }
[
  "mongod://admin:s3cret@db/app", "mongodb://admin:s3cret/x@db/app", "mongodb://admin:s3cret@db:99999/app",
  "mongodb://db/app?tlsCertificateKeyFilePassword=s3cret&bad", "admin:s3cret", "s3cret:27017", ""
].each do |uri|
  puts refused { Mongoid::Store.configure(uri) }
end
"##;

const EXPECTED: &str = r##"configured: true
another environment: nil
count: 1
Mongoid::Store: not configured (config/mongoid.yml has no client for this environment, or Mongoid::Store.configure was not called)
count: 1
leased: yes
without foreign keys: yes
captured: yes, 0 statements
adapter: mongodb, file ""
Db.exec: this app keeps its data in MongoDB, through Mongoid, and has no SQL database
MongoAdapter.select_rows: this app keeps its data in MongoDB, through Mongoid, and has no SQL database
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
The MongoDB driver can't use the URI it was given (Mongo::Error::InvalidURI). The URI is not shown, as it may hold a password: check its scheme (mongodb:// or mongodb+srv://), its hosts and options, and that the user, the password and the database are percent-encoded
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

type Run = fn(&str, emit_and_run::Overlay, &str, &[(&str, &str)]) -> Option<String>;

/// `last` is how each tree is asked to seed.
fn runs(test: &str, app: emit_and_run::Overlay, run: Run, main: &str, last: &str) {
    let Some(db) = mongo_probe::mongo_test_db(test) else { return };
    let uri = format!("{}/{}", db.url, db.database);
    let _dropped = Database(uri.clone());
    let app = app.write("db/seeds.rb", "puts \"seeded\"\n");
    let program = format!("require_relative \"{main}\"\n{PROGRAM}{last}\n");
    if let Some(printed) = run(test, app, &program, &[("MONGODB_URI", &uri), ("RAILS_ENV", "production"), ("SECRET_KEY_BASE", "tree")]) {
        assert_eq!(printed, EXPECTED, "{test}");
    }
}

/// Mongoid's configuration and no model yet, as `rails generate mongoid:config` leaves a new app.
fn no_document() -> emit_and_run::Overlay {
    let app = emit_and_run::empty_app();
    let app = app.write("Gemfile", include_str!("../fixtures/tiny-mongoid/Gemfile"));
    app.write("config/mongoid.yml", include_str!("../fixtures/tiny-mongoid/config/mongoid.yml")).write("config/routes.rb", "Rails.application.routes.draw do\nend\n")
}

/// It with the base class that `rails new` writes.
fn no_document_but_a_base_class() -> emit_and_run::Overlay {
    no_document().write("app/models/application_record.rb", "class ApplicationRecord < ActiveRecord::Base\n  primary_abstract_class\nend\n")
}

const RUBY_SEED: &str = "Rails.application.load_seed";
/// The executable's own command, which ends the process, after what its compiled check of a URI refuses.
const SPINEL_SEED: &str = r##"
{
  "mongodb+srv://u:s3cret@db/app" => "The MongoDB URI is mongodb+srv://, which needs TLS, and this app was built without it: put `ssl: true` in `clients.default.options` of config/mongoid.yml and build it again",
  "mongodb://db/app?appName=a&TLS=true" => "The MongoDB URI has `tls`, which needs TLS, and this app was built without it: put `ssl: true` in `clients.default.options` of config/mongoid.yml and build it again",
  "mongodb://db/app?w=s3cret" => "The MongoDB URI's `w` is not supported on the spinel target, whose driver would skip it"
}.each do |uri, message|
  ENV["MONGODB_URI"] = uri
  said = refused { MongoidConfig.configure("production") }.to_s
  raise "refused with: " + said unless said == message
end
Main.start(["db:seed"])
puts "not reached"
"##;

#[test]
fn the_ruby_tree_boots_and_connects() {
    runs("the_ruby_tree_boots_and_connects", tiny_mongoid(), on_cruby_in, "main", RUBY_SEED);
}

#[test]
fn the_ruby_tree_of_an_app_with_no_document_boots_and_connects() {
    let test = "the_ruby_tree_of_an_app_with_no_document_boots_and_connects";
    for app in [no_document(), no_document_but_a_base_class()] {
        runs(test, app, on_cruby_in, "main", RUBY_SEED);
    }
}

/// A compile of a whole app takes gigabytes: one at a time.
static SPINEL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn the_spinel_tree_builds_and_connects() {
    let _one = SPINEL.lock().unwrap_or_else(|held| held.into_inner());
    runs("the_spinel_tree_builds_and_connects", tiny_mongoid(), on_spin, "../main", SPINEL_SEED);
}

#[test]
fn the_spinel_tree_of_an_app_with_no_document_builds_and_connects() {
    let _one = SPINEL.lock().unwrap_or_else(|held| held.into_inner());
    let test = "the_spinel_tree_of_an_app_with_no_document_builds_and_connects";
    runs(test, no_document_but_a_base_class(), on_spin, "../main", SPINEL_SEED);
}

/// `rake db:seed` runs db/seeds.rb. Bundler's part is left out: the gems are this Ruby's.
#[cfg(unix)]
#[test]
fn rake_seeds() {
    use std::os::unix::fs::PermissionsExt;
    let test = "rake_seeds";
    if !mongo_gem(test) {
        return;
    }
    let (tree, _) = tiny_mongoid().write("db/seeds.rb", "puts \"seeded with \" + ActiveRecord.adapter.to_s\n").emit(BuildTarget::Ruby);
    let bundle = tree.join("stand-in/bundle");
    std::fs::create_dir(tree.join("stand-in")).unwrap();
    std::fs::write(&bundle, "#!/bin/sh\nshift\nexec \"$@\"\n").unwrap();
    std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", tree.join("stand-in").display(), std::env::var("PATH").unwrap());
    let env = [("PATH", path.as_str()), ("RAILS_ENV", "production"), ("SECRET_KEY_BASE", "tree")];
    assert_eq!(ruby_in(&tree, "exec('rake', '--silent', 'db:seed')", &env), "seeded with MongoAdapter\n");
}

/// The adapter of a test is the one that says there is no SQL.
#[test]
fn a_test_has_the_mongo_adapter() {
    let program = "require_relative \"test/test_helper\"\nputs ActiveRecord.adapter.to_s\n";
    if let Some(printed) = on_cruby_in("a_test_has_the_mongo_adapter", tiny_mongoid(), program, &[("RAILS_ENV", "test")]) {
        assert_eq!(printed, "MongoAdapter\n");
    }
}

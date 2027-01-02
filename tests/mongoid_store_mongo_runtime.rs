//! `Mongoid::Store` (runtime/ruby/mongoid/store.rb) over the MongoDB
//! driver (runtime/spinel/mongo_driver.rb), on both runtimes that have it.
//!
//! One program calls every method of the store and prints what it read, what
//! the documents then held and, from the server's own log of them, the
//! commands it sent. CRuby runs it with the `mongo` gem, and Spinel compiles
//! it with spinel-mongo. Each must print exactly `EXPECTED`, so the two agree.
//! `both_files_declare_the_same_driver` needs none of that.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.1 \
//!   ROUNDHOUSE_MONGO_TEST_URL=mongodb://127.0.0.1:27017 \
//!   cargo test --test mongoid_store_mongo_runtime
//!
//! Without a server, the gem, Spinel or the two SPINEL_MONGO variables a test
//! says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED set it fails
//! (tests/support/mongo_probe.rs). Each run has a database of its own, dropped
//! when it finishes.

#[path = "support/db_contract.rs"]
mod db_contract;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/scratch.rs"]
mod scratch;

use std::path::{Path, PathBuf};
use std::process::Command;

use mongo_probe::MongoTestDb;

/// The runtime's files, where an emitted tree has them.
const RUNTIME: [(&str, &str); 4] = [
    ("runtime/spinel/mongo_driver.rb", "runtime/mongo_driver.rb"),
    ("runtime/spinel/mongo_driver.rbs", "sig/runtime/mongo_driver.rbs"),
    ("runtime/ruby/mongoid/store.rb", "runtime/mongoid/store.rb"),
    ("runtime/ruby/mongoid/store.rbs", "sig/runtime/mongoid/store.rbs"),
];

/// What mongo_driver.rbs declares and the driver's sig/mongo.rbs doesn't yet.
/// The driver has the methods; its file types only what its examples call.
const UNDECLARED: [&str; 5] = [
    "    def update_many: (Hash[String | Symbol, untyped] filter, Hash[String | Symbol, untyped] update, ?Hash[Symbol, untyped] options) -> Mongo::Operation::Update::Result\n",
    "    def delete_many: (?Hash[String | Symbol, untyped]? filter, ?Hash[Symbol, untyped] options) -> Mongo::Operation::Delete::Result\n",
    "        def deleted_count: () -> Integer\n",
    "    def indexes: (?Hash[Symbol, untyped] options) -> Mongo::Index::View\n",
    "  module Index\n    class View\n      def create_one: (Hash[String, untyped] keys, ?Hash[Symbol, untyped] options) -> Mongo::Operation::Result\n      def drop_one: (untyped name) -> Mongo::Operation::Result\n      def each: () { (BSON::Document) -> void } -> void\n    end\n  end\n\n",
];

#[test]
fn the_store_on_cruby() {
    let Some(db) = TestDb::new("the_store_on_cruby") else { return };
    let dir = program("mongoid-store-cruby");
    // The gem logs to stdout unless told otherwise.
    let script = "require 'mongo'; Mongo::Logger.logger.level = Logger::WARN; load ARGV.shift";
    let mut ruby = Command::new("ruby");
    ruby.args(["-e", script, "contract.rb"]).envs(db.env()).current_dir(&dir);
    compare(&db_contract::run_bounded(&mut ruby, db_contract::LANE_DEADLINE, "ruby must be on PATH"));
}

#[test]
fn the_store_on_spinel() {
    let test = "the_store_on_spinel";
    let Some(db) = TestDb::new(test) else { return };
    let compiler = std::env::var("SPINEL").unwrap_or_else(|_| "spinel".into());
    if !Command::new(&compiler).arg("--version").output().is_ok_and(|out| out.status.success()) {
        return missing(test, &format!("{compiler} can't be run"));
    }
    let Some(driver) = spinel_mongo(test) else { return };
    let dir = program("mongoid-store-spinel");
    // spin gives the compiler a package's own .rbs files too.
    let compiled = Command::new(&compiler)
        .arg("-I")
        .arg(&driver)
        .args(["--rbs", "sig", "--rbs"])
        .arg(&driver)
        .args(["contract.rb", "-o", "contract"])
        .current_dir(&dir)
        .output()
        .expect("spawn spinel");
    assert!(
        compiled.status.success(),
        "spinel contract.rb:\n{}{}",
        String::from_utf8_lossy(&compiled.stdout),
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut contract = Command::new(dir.join("contract"));
    contract.envs(db.env()).current_dir(&dir);
    compare(&db_contract::run_bounded(&mut contract, db_contract::LANE_DEADLINE, "Spinel did not leave the program behind"));

    let ours = std::fs::read_to_string(root().join("runtime/spinel/mongo_driver.rbs")).expect("read mongo_driver.rbs");
    let theirs = std::fs::read_to_string(driver.join("sig/mongo.rbs")).expect("read spinel-mongo's sig/mongo.rbs");
    let mut shared = declarations(&ours).to_string();
    for line in UNDECLARED {
        assert_eq!(shared.matches(line).count(), 1, "mongo_driver.rbs declares this once: {line}");
        shared = shared.replacen(line, "", 1);
    }
    assert_eq!(shared, declarations(&theirs), "mongo_driver.rbs isn't the driver's sig/mongo.rbs");
}

/// store.rbs repeats MongoDriver's signatures, and Spinel reads both files.
#[test]
fn both_files_declare_the_same_driver() {
    let block = |file: &str| -> Vec<String> {
        let rbs = std::fs::read_to_string(root().join(file)).unwrap_or_else(|e| panic!("read {file}: {e}"));
        let lines = rbs.lines().skip_while(|line| *line != "module MongoDriver").take_while(|line| *line != "end");
        lines.filter(|line| line.trim() != "%a{abstract}").map(str::to_string).collect()
    };
    let driver = block("runtime/spinel/mongo_driver.rbs");
    assert!(driver.len() > 1, "mongo_driver.rbs declares MongoDriver");
    assert_eq!(block("runtime/ruby/mongoid/store.rbs"), driver);
}

/// The part of an .rbs file that types the driver.
fn declarations(rbs: &str) -> &str {
    rbs.find("module BSON").map(|at| &rbs[at..]).expect("module BSON")
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The contract program beside the runtime files it requires.
fn program(name: &str) -> PathBuf {
    let dir = scratch::dir(name);
    for (from, to) in RUNTIME {
        let to = dir.join(to);
        std::fs::create_dir_all(to.parent().unwrap()).expect("make the runtime's directory");
        std::fs::copy(root().join(from), &to).unwrap_or_else(|e| panic!("copy {from}: {e}"));
    }
    std::fs::write(dir.join("contract.rb"), CONTRACT).expect("write contract.rb");
    dir
}

/// A checkout of spinel-mongo at SPINEL_MONGO_REF.
fn spinel_mongo(test: &str) -> Option<PathBuf> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (Some(repo), Some(version)) = (var("SPINEL_MONGO_REPO"), var("SPINEL_MONGO_REF")) else {
        missing(test, "SPINEL_MONGO_REPO and SPINEL_MONGO_REF don't name the driver");
        return None;
    };
    let dir = scratch::dir("spinel-mongo");
    let cloned = Command::new("git")
        .args(["-c", "advice.detachedHead=false", "clone", "--quiet", "--depth", "1", "--branch", &version, &repo])
        .arg(&dir)
        .output()
        .expect("git");
    assert!(cloned.status.success(), "clone {repo} at {version}: {}", String::from_utf8_lossy(&cloned.stderr));
    Some(dir)
}

fn missing(test: &str, what: &str) {
    let required = std::env::var(mongo_probe::REQUIRED_VAR).is_ok_and(|v| !v.is_empty());
    assert!(!required, "{test}: {} is set, but {what}", mongo_probe::REQUIRED_VAR);
    eprintln!("skipped {test}: {what}");
}

fn compare(printed: &str) {
    let (mut found, mut expected) = (printed.lines(), EXPECTED.trim_start().lines());
    for number in 1.. {
        match (found.next(), expected.next()) {
            (None, None) => return,
            (found, expected) => assert_eq!(found, expected, "line {number} of the program's output"),
        }
    }
}

/// A database of the test's own, dropped at its end whether it passed or not.
struct TestDb(MongoTestDb);

impl TestDb {
    fn new(test: &str) -> Option<Self> {
        mongo_probe::mongo_test_db(test).map(TestDb)
    }

    fn uri(&self) -> String {
        format!("{}/{}", self.0.url, self.0.database)
    }

    fn env(&self) -> [(&str, String); 2] {
        [("MONGODB_URI", self.uri()), ("MONGODB_DATABASE", self.0.database.clone())]
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        // A program that stopped halfway may have left the server logging its commands.
        let script = "require 'mongo'; Mongo::Logger.logger.level = Logger::FATAL
            database = Mongo::Client.new(ARGV[0]).database
            database.command(profile: 0)
            database.drop";
        let out = Command::new("ruby").args(["-e", script, &self.uri()]).output().expect("ruby");
        if !std::thread::panicking() {
            assert!(out.status.success(), "drop {}: {}", self.0.database, String::from_utf8_lossy(&out.stderr));
        }
    }
}

const CONTRACT: &str = r##"require "bigdecimal"
require_relative "runtime/mongoid/store"

NAME = "shipments"
BASE = "0123456789abcdef0123"

def id(n)
  BSON::ObjectId.from_string(BASE + n.to_s.rjust(4, "0"))
end

# A value as text, its class included where the text alone doesn't say it.
def shown(v)
  if v.is_a?(Hash)
    parts = []
    v.each { |k, x| parts.push(k.to_s + ": " + shown(x)) }
    "{" + parts.join(", ") + "}"
  elsif v.is_a?(Array)
    parts = []
    v.each { |x| parts.push(shown(x)) }
    "[" + parts.join(", ") + "]"
  elsif v.is_a?(BSON::ObjectId)
    "id " + v.to_s[-4, 4]
  elsif v.is_a?(Time)
    "time " + (v.to_i * 1000 + v.usec / 1000).to_s
  elsif v.is_a?(BigDecimal)
    # The gem reads a Decimal128 as this, and spinel-mongo as the next.
    "decimal " + BSON::Decimal128.new(v.to_s).to_s
  elsif v.is_a?(BSON::Decimal128)
    "decimal " + v.to_s
  elsif v.is_a?(String)
    "\"" + v + "\""
  elsif v.nil?
    "null"
  else
    v.to_s
  end
end

# What the server holds and was sent, asked on a connection of its own.
class Server
  SENT = ["getMore", "q", "u", "filter", "pipeline", "key", "query", "sort", "skip", "limit"].freeze

  def initialize(client)
    @client = client
  end

  def database
    @client.database.name
  end

  # Whether a connection opened under this appName is left. A closed one takes
  # the server a moment to drop.
  def connected?(app)
    pipeline = [{ "$currentOp" => { "allUsers" => true, "idleConnections" => true } }, { "$match" => { "appName" => app } }]
    50.times do
      reply = @client.use("admin").database.command({ "aggregate" => 1, "cursor" => {}, "pipeline" => pipeline }).first
      return false if reply["cursor"]["firstBatch"].empty?
      sleep 0.1
    end
    true
  end

  # The BSON type of each field, which tells int from long and null from missing.
  def types(id, fields)
    ask = BSON::Document.new
    fields.each { |f| ask[f] = { "$type" => "$" + f } }
    reply = @client.database.command({ "aggregate" => NAME, "cursor" => {},
                                       "pipeline" => [{ "$match" => { "_id" => id } }, { "$project" => ask }] }).first
    found = reply["cursor"]["firstBatch"][0]
    parts = []
    fields.each { |f| parts.push(f + " " + found[f].to_s) }
    parts.join(", ")
  end

  # The commands on the collection the block sends, as the server logged them.
  def sent
    log = @client["system.profile"]
    where = { "ns" => @client.database.name + "." + NAME }
    seen = log.count_documents(where)
    @client.database.command({ "profile" => 2 })
    yield
    @client.database.command({ "profile" => 0 })
    lines = []
    log.find(where).sort({ "$natural" => 1 }).skip(seen).each do |entry|
      command = entry["command"]
      # Only spinel-mongo closes a cursor it left early; the gem lets the server time it out.
      next if command.key?("killCursors")
      parts = [entry["op"].to_s]
      SENT.each { |k| parts.push(k == "getMore" ? k : k + " " + shown(command[k])) if command.key?(k) }
      parts.push("upsert") if command["upsert"] == true
      lines.push(parts.join(" "))
    end
    lines
  end
end

def say(step, lines)
  puts step + ":" + (lines.empty? ? " nothing" : "")
  lines.each { |line| puts "  " + line }
end

def document(n)
  doc = Mongoid::Store.find_one(NAME, { "_id" => id(n) })
  doc.nil? ? "none" : shown(doc)
end

def names(filter, sort, skip, limit)
  found = []
  Mongoid::Store.each(NAME, filter, sort, skip, limit) { |doc| found.push(doc["name"].to_s) }
  found.join(" ")
end

# The code of the server's error, which must reach the caller.
def refused(step)
  yield
  puts step + " passed"
rescue Mongo::Error::OperationFailure => e
  puts step + ": " + e.code.to_s
end

# --- configure

begin
  Mongoid::Store.count(NAME, {})
rescue => e
  puts e.message
end

uri = ENV.fetch("MONGODB_URI")
# Not through the store or its driver file, so a wrong database there shows.
server = Server.new(Mongo::Client.new(uri))
puts "the test's database: " + (server.database == ENV.fetch("MONGODB_DATABASE")).to_s

first = "first " + server.database
second = "second " + server.database
Mongoid::Store.configure(uri + "?appName=" + first.sub(" ", "%20"))
Mongoid::Store.count(NAME, {})
begin
  Mongoid::Store.configure("nonsense://127.0.0.1")
  puts "a bad URI passed"
rescue RuntimeError
  puts "a bad URI is refused, and the store still counts " + Mongoid::Store.count(NAME, {}).to_s
end
Mongoid::Store.configure(uri + "?appName=" + second.sub(" ", "%20"))
Mongoid::Store.count(NAME, {})
puts "connected as the first: " + server.connected?(first).to_s + ", as the second: " + server.connected?(second).to_s

# --- insert and find_one

coal = BSON::Document.new
coal["_id"] = id(1)
coal["name"] = "Coal"
coal["tons"] = 120
coal["grams"] = 2_147_483_648
coal["rate"] = 12.5
coal["hazardous"] = true
coal["price"] = BigDecimal("1234.5")
coal["departs_at"] = Time.utc(2026, 2, 3, 4, 5, 6, 789_000)
coal["depot_id"] = id(9001)
coal["cargo"] = nil
coal["tags"] = ["bulk", 7, nil]
coal["manifest"] = { "wagons" => 12, "crew" => { "lead" => "Ada" } }
coal["inspections"] = [{ "_id" => id(9101), "inspector" => "Ann", "fee" => BigDecimal("0.10") }]
say("insert", server.sent { Mongoid::Store.insert(NAME, coal) })
fields = ["_id", "tons", "grams", "rate", "hazardous", "price", "departs_at", "depot_id", "cargo", "tags", "manifest",
          "inspections", "nowhere"]
puts server.types(id(1), fields)
puts document(1)
say("find_one", server.sent { Mongoid::Store.find_one(NAME, { "name" => "Coal" }) })
puts "unknown: " + document(404)

steel = BSON::Document.new
steel["_id"] = id(2)
steel["name"] = "Steel"
steel["price"] = BigDecimal("-0.01")
steel["departs_at"] = Time.utc(1969, 12, 31, 23, 59, 59, 999_000)
Mongoid::Store.insert(NAME, steel)

refused("a second insert of an _id") { Mongoid::Store.insert(NAME, steel) }

# Another collection.
depot = BSON::Document.new
depot["_id"] = id(9001)
Mongoid::Store.insert("depots", depot)
puts "depots: " + Mongoid::Store.count("depots", {}).to_s + ", shipments: " + Mongoid::Store.count(NAME, {}).to_s

# --- nil and a missing field

found = Mongoid::Store.find_one(NAME, { "_id" => id(2) })
puts "steel has cargo: " + (found.nil? ? "no document" : found.key?("cargo").to_s)
found = Mongoid::Store.find_one(NAME, { "_id" => id(1) })
puts "coal has cargo: " + (found.nil? ? "no document" : found.key?("cargo").to_s)
puts "cargo nil: " + names({ "cargo" => nil }, { "_id" => 1 }, 0, 0)
puts "cargo missing: " + names({ "cargo" => { "$exists" => false } }, { "_id" => 1 }, 0, 0)

# --- update

none = {}
say("update both", server.sent { Mongoid::Store.update(NAME, id(1), { "tons" => 130, "rate" => nil }, { "depot_id" => true }) })
puts document(1)
puts server.types(id(1), ["rate", "depot_id"])
say("update set", server.sent { Mongoid::Store.update(NAME, id(1), { "cargo" => "anthracite" }, none) })
say("update unset", server.sent { Mongoid::Store.update(NAME, id(1), none, { "cargo" => true }) })
puts server.types(id(1), ["cargo"])
before = document(1)
say("update nothing", server.sent { Mongoid::Store.update(NAME, id(1), none, none) })
puts "unchanged: " + (document(1) == before).to_s
puts "steel: " + document(2)
say("update unknown", server.sent { Mongoid::Store.update(NAME, id(404), { "tons" => 1 }, none) })
puts "unknown: " + document(404)
refused("an update of the _id") { Mongoid::Store.update(NAME, id(2), { "_id" => id(3) }, none) }

# --- push

bo = { "_id" => id(9102), "inspector" => "Bo", "passed" => false }
cy = { "_id" => id(9103), "inspector" => "Cy" }
di = { "_id" => id(9104), "inspector" => "Di" }
touch = { "updated_at" => Time.utc(2026, 3, 1) }
say("push one", server.sent { Mongoid::Store.push(NAME, id(1), "inspections", bo, touch) })
say("push several", server.sent { Mongoid::Store.push(NAME, id(1), "inspections", { "$each" => [cy, di] }, none) })
puts document(1)
Mongoid::Store.push(NAME, id(2), "inspections", { "_id" => id(9105), "inspector" => "Ed" }, none)
puts "a new list: " + document(2)
say("push several and set", server.sent { Mongoid::Store.push(NAME, id(2), "inspections", { "$each" => [cy, di] }, touch) })
refused("a push to a string") { Mongoid::Store.push(NAME, id(2), "name", cy, none) }

# --- delete

say("delete", server.sent { Mongoid::Store.delete(NAME, id(1)) })
Mongoid::Store.delete(NAME, id(404))
puts "left: " + names({}, { "_id" => 1 }, 0, 0)
Mongoid::Store.delete(NAME, id(2))

# --- each, over more documents than the server's first batch of 101

(1..250).each do |n|
  doc = BSON::Document.new
  doc["_id"] = id(n)
  doc["name"] = "w" + n.to_s
  doc["n"] = n
  doc["kind"] = n % 3 == 0 ? "flat" : "box"
  doc["depot_id"] = id(9000 + n % 2)
  Mongoid::Store.insert(NAME, doc)
end

def walk(filter, sort, skip, limit)
  seen = []
  Mongoid::Store.each(NAME, filter, sort, skip, limit) do |doc|
    n = doc["n"]
    seen.push(n) if n.is_a?(Integer)
  end
  sum = 0
  seen.each { |n| sum += n }
  seen.empty? ? "none" : seen.length.to_s + " from " + seen[0].to_s + " to " + seen[-1].to_s + ", sum " + sum.to_s
end

all = ""
say("each", server.sent { all = walk({}, { "_id" => 1 }, 0, 0) })
puts all
none_asked = ""
say("each unsorted", server.sent { none_asked = walk({ "n" => { "$lte" => 3 } }, none, 0, 0) })
puts none_asked
page = ""
say("each skip and limit", server.sent { page = walk({}, { "n" => -1 }, 20, 110) })
puts page
by_kind = ""
say("each by two keys", server.sent { by_kind = walk({}, { "kind" => 1, "n" => -1 }, 0, 0) })
puts by_kind
puts "skip one: " + walk({}, { "n" => 1 }, 1, 0)
puts "limit one: " + walk({}, { "n" => 1 }, 0, 1)
puts "skip alone: " + walk({}, { "n" => 1 }, 240, 0)
puts "limit alone: " + walk({}, { "n" => 1 }, 0, 5)
puts "past the end: " + walk({}, { "n" => 1 }, 250, 0)
refused("an unknown operator") { walk({ "n" => { "$nope" => 1 } }, none, 0, 0) }
# A query for each document of another, whose cursor is still open.
again = 0
Mongoid::Store.each(NAME, {}, { "n" => 1 }, 0, 0) do |doc|
  other = Mongoid::Store.find_one(NAME, { "_id" => doc["_id"] })
  again += 1 if !other.nil? && other["n"] == doc["n"]
end
puts "found again: " + again.to_s

# --- count and distinct

say("count", server.sent { Mongoid::Store.count(NAME, { "kind" => "flat" }) })
puts Mongoid::Store.count(NAME, { "kind" => "flat" }).to_s + " of " + Mongoid::Store.count(NAME, {}).to_s + ", none " +
     Mongoid::Store.count(NAME, { "kind" => "tank" }).to_s
say("distinct", server.sent { Mongoid::Store.distinct(NAME, "kind", {}) })
puts shown(Mongoid::Store.distinct(NAME, "kind", {}))
puts shown(Mongoid::Store.distinct(NAME, "depot_id", { "n" => { "$lte" => 2 } }))
puts shown(Mongoid::Store.distinct(NAME, "n", { "n" => { "$lt" => 4 } }))
puts shown(Mongoid::Store.distinct(NAME, "n", { "kind" => "tank" }))
"##;

const EXPECTED: &str = r##"
Mongoid::Store: not configured (config/mongoid.yml has no client for this environment, or Mongoid::Store.configure was not called)
the test's database: true
a bad URI is refused, and the store still counts 0
connected as the first: false, as the second: true
insert:
  insert
_id objectId, tons int, grams long, rate double, hazardous bool, price decimal, departs_at date, depot_id objectId, cargo null, tags array, manifest object, inspections array, nowhere missing
{_id: id 0001, name: "Coal", tons: 120, grams: 2147483648, rate: 12.5, hazardous: true, price: decimal 1234.5, departs_at: time 1770091506789, depot_id: id 9001, cargo: null, tags: ["bulk", 7, null], manifest: {wagons: 12, crew: {lead: "Ada"}}, inspections: [{_id: id 9101, inspector: "Ann", fee: decimal 0.1}]}
find_one:
  query filter {name: "Coal"}
unknown: none
a second insert of an _id: 11000
depots: 1, shipments: 2
steel has cargo: false
coal has cargo: true
cargo nil: Coal Steel
cargo missing: Steel
update both:
  update q {_id: id 0001} u {$unset: {depot_id: true}, $set: {tons: 130, rate: null}}
{_id: id 0001, name: "Coal", tons: 130, grams: 2147483648, rate: null, hazardous: true, price: decimal 1234.5, departs_at: time 1770091506789, cargo: null, tags: ["bulk", 7, null], manifest: {wagons: 12, crew: {lead: "Ada"}}, inspections: [{_id: id 9101, inspector: "Ann", fee: decimal 0.1}]}
rate null, depot_id missing
update set:
  update q {_id: id 0001} u {$set: {cargo: "anthracite"}}
update unset:
  update q {_id: id 0001} u {$unset: {cargo: true}}
cargo missing
update nothing: nothing
unchanged: true
steel: {_id: id 0002, name: "Steel", price: decimal -0.01, departs_at: time -1}
update unknown:
  update q {_id: id 0404} u {$set: {tons: 1}}
unknown: none
an update of the _id: 66
push one:
  update q {_id: id 0001} u {$push: {inspections: {_id: id 9102, inspector: "Bo", passed: false}}, $set: {updated_at: time 1772323200000}}
push several:
  update q {_id: id 0001} u {$push: {inspections: {$each: [{_id: id 9103, inspector: "Cy"}, {_id: id 9104, inspector: "Di"}]}}}
{_id: id 0001, name: "Coal", tons: 130, grams: 2147483648, rate: null, hazardous: true, price: decimal 1234.5, departs_at: time 1770091506789, tags: ["bulk", 7, null], manifest: {wagons: 12, crew: {lead: "Ada"}}, inspections: [{_id: id 9101, inspector: "Ann", fee: decimal 0.1}, {_id: id 9102, inspector: "Bo", passed: false}, {_id: id 9103, inspector: "Cy"}, {_id: id 9104, inspector: "Di"}], updated_at: time 1772323200000}
a new list: {_id: id 0002, name: "Steel", price: decimal -0.01, departs_at: time -1, inspections: [{_id: id 9105, inspector: "Ed"}]}
push several and set:
  update q {_id: id 0002} u {$push: {inspections: {$each: [{_id: id 9103, inspector: "Cy"}, {_id: id 9104, inspector: "Di"}]}}, $set: {updated_at: time 1772323200000}}
a push to a string: 2
delete:
  remove q {_id: id 0001} limit 1
left: Steel
each:
  query filter {} sort {_id: 1}
  getmore getMore
250 from 1 to 250, sum 31375
each unsorted:
  query filter {n: {$lte: 3}}
3 from 1 to 3, sum 6
each skip and limit:
  query filter {} sort {n: -1} skip 20 limit 110
  getmore getMore
110 from 230 to 121, sum 19305
each by two keys:
  query filter {} sort {kind: 1, n: -1}
  getmore getMore
250 from 250 to 3, sum 31375
skip one: 249 from 2 to 250, sum 31374
limit one: 1 from 1 to 1, sum 1
skip alone: 10 from 241 to 250, sum 2455
limit alone: 5 from 1 to 5, sum 15
past the end: none
an unknown operator: 2
found again: 250
count:
  command pipeline [{$match: {kind: "flat"}}, {$group: {_id: 1, n: {$sum: 1}}}]
83 of 250, none 0
distinct:
  command key "kind" query {}
["box", "flat"]
[id 9000, id 9001]
[1, 2, 3]
[]
"##;

//! What a Mongoid document's fields make of the values given to them, on
//! both runtimes that have documents.
//!
//! `tests/mongoid_oracle/` holds what Mongoid 9.1.1 did on a real server,
//! copied from freighthouse's `flatcar/test/mongoid_oracle`. One emitted app
//! is given the same values, on CRuby with the `mongo` gem and compiled by
//! Spinel with spinel-mongo, and each must answer as recorded:
//!
//! - `casts.expected`: what each type's reader answers, and what the document
//!   holds. `read back`, after a load, is not compared yet.
//! - `writes.expected`, its first section: the fields of a new document, in
//!   the order an insert writes them.
//!
//! `tests/mongoid_documents/` holds more questions, put to both the same way:
//! `checks.expected` is what `checks.rb` printed for the same models with
//! Mongoid 9.1.1 and mongo 2.26.0, on a host in UTC. Record it again rather
//! than edit it.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.0 \
//!   cargo test --test mongoid_cast_runtime
//!
//! No server is needed. Without the gem, Spinel or the two SPINEL_MONGO
//! variables a test says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED
//! set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use roundhouse::project::BuildTarget;

const CASTS: &str = include_str!("mongoid_oracle/casts.expected");
const WRITES: &str = include_str!("mongoid_oracle/writes.expected");

const MODELS: &str = include_str!("mongoid_documents/models.rb");
const CHECKS: &str = include_str!("mongoid_documents/checks.rb");
const CHECKED: &str = include_str!("mongoid_documents/checks.expected");

/// The recorded types, with the model that has a field `v` of each.
const TYPES: [(&str, &str); 11] = [
    ("String", "TextCast"),
    ("Integer", "WholeCast"),
    ("Float", "DecimalCast"),
    ("BigDecimal", "ExactCast"),
    ("Mongoid::Boolean", "FlagCast"),
    ("Time", "MomentCast"),
    ("DateTime", "StampCast"),
    ("Date", "DayCast"),
    ("BSON::ObjectId", "RefCast"),
    ("Array", "ListCast"),
    ("Hash", "TableCast"),
];

/// 2**63, which Spinel has no Integer for: a program with it doesn't compile there.
const TOO_BIG: &str = "9223372036854775808";
/// What `stored` prints for an Integer that BSON has no type for.
const PAST_INT64: &str = " | (past int64)";
/// Where Spinel can't give what Mongoid does, for the same reason. It raises, so no wrong number is stored.
const SPINEL_RAISES: [(&str, &str); 1] = [("Integer", "1.0e+20")];

/// flatcar's `Oracle::Wagon`.
const WAGON: &str = r#"class Wagon
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :tons, type: Integer
  field :state, type: String, default: "empty"
  field :axles, type: Integer, default: -> { 2 + 2 }
  field :rt, as: :rate, type: Float
  field :sealed, type: Mongoid::Boolean
  field :due, type: Time
end
"#;

/// The recorded steps of `writes.expected`, each by its name there, without the save.
const STEPS: [(&str, &str); 16] = [
    ("new with nothing", "Wagon.new"),
    ("new, in the declared order", "Wagon.new(name: \"a\", tons: 1, state: \"full\", axles: 6, rate: 1.5, sealed: true)"),
    ("new, in another order", "Wagon.new(rate: 1.5, tons: 1, name: \"a\")"),
    ("assigned after new", "w = Wagon.new(tons: 1); w.name = \"a\"; w"),
    ("a default assigned in new", "Wagon.new(axles: 6, name: \"a\")"),
    ("a default assigned after new", "w = Wagon.new(name: \"a\"); w.state = \"full\"; w.tons = 1; w"),
    ("assigned twice", "w = Wagon.new(name: \"a\", tons: 1); w.name = \"b\"; w"),
    ("attributes= after new", "w = Wagon.new(name: \"a\"); w.attributes = { sealed: false, tons: 1 }; w"),
    ("by the stored name", "Wagon.new(rt: 1.5, name: \"a\")"),
    ("string keys", "Wagon.new(\"tons\" => 1, \"name\" => \"a\")"),
    ("nil in new", "Wagon.new(name: nil, tons: 1, state: nil)"),
    ("nil after new", "w = Wagon.new(tons: 1); w.name = nil; w"),
    ("a blank that casts to nil", "Wagon.new(name: \"\", tons: \"\", rate: \"\", sealed: \"\", due: \"\")"),
    ("a timestamp given", "Wagon.new(created_at: Time.utc(2026, 1, 2), name: \"a\")"),
    ("_id given last", "Wagon.new(name: \"a\", _id: BSON::ObjectId.from_string(HEX))"),
    ("an unknown field", "Wagon.new(name: \"a\", nope: 1)"),
];

/// What the recordings have no line for: a field's other names, its writer called by the model's own, and the
/// defaults that are not plain.
const CRATE: &str = r#"class Crate
  include Mongoid::Document
  field :code, type: String
  field :w, as: :weight, type: Integer, default: 3
  field :tags, type: Array, default: ["new", "it's"]
  field :extra, type: Hash, default: { "k" => [1, nil] }
  field :label, type: String, default: -> { code.to_s + "!" }
  field :note, type: String, default: -> { nil }
  field :fragile, type: Mongoid::Boolean, default: false
  field :price, type: BigDecimal
  attr_accessor :hint

  def code=(value)
    super(value.to_s.upcase)
  end
end
"#;

/// In the app, since a method nothing in the emitted tree calls is left out of it.
const CRATES: &str = r#"class Crates
  def self.predicates(crate)
    [crate.id?, crate._id?, crate.w?, crate.weight?, crate.code?, crate.note?, crate.fragile?, crate.tags?]
  end

  def self.heavier(crate)
    crate.weight = crate.weight.to_i + 1
    crate.w = crate.w.to_i + 1
    crate.weight
  end
end

class Parcels
  def self.predicates(parcel)
    [parcel.name?, parcel.due?, parcel.at?, parcel.day?, parcel.amount?, parcel.tons?, parcel.rate?, parcel.sealed?, parcel.tags?, parcel.extra?, parcel.ref?, parcel.created_at?]
  end

  def self.extras(parcel)
    parcel.extra[:added] = 1
    [parcel.extra[:a], parcel.extra["a"], parcel.extra.key?(:a), parcel.extra.dig(:a, :b), parcel.extra.fetch(:none, 0), parcel.extra["added"]]
  end

  # What a view's JSON is written from.
  def self.texts(parcel)
    [parcel.due_raw, parcel.at_raw, parcel.day_raw]
  end
end
"#;

const ACCESSORS: &str = r#"a = Crate.new(code: "x", hint: "h")
b = Crate.new
puts "new: " + stored(a.attributes) + " " + a.hint.to_s
puts "ids: " + [a.id.is_a?(BSON::ObjectId), a.id == b.id, a.id == a._id].inspect
puts "id given: " + [Crate.new(id: HEX).id.to_s, Crate.new(_id: HEX).id.to_s].inspect
b._id = HEX
puts "id assigned: " + shown(b.id) + " " + shown(b[:_id]) + " " + shown(b["id"])
a.tags.push("more")
puts "a default is each document's own: " + b.tags.inspect
a.w = "7"
puts "stored name: " + [a.w, a.weight, a[:w], a["weight"]].inspect
a.weight = "8"
puts "alias: " + [a.w, a.weight, Crates.heavier(a)].inspect
a[:w] = "9"
puts "[]= stored name: " + a.weight.inspect
a["weight"] = "10"
puts "[]= alias: " + a.w.inspect + " " + stored(a.attributes["w"])
puts "predicates: " + Crates.predicates(a).inspect
puts "unknown: " + a["nope"].inspect + " " + attempt { a["nope"] = 1; "assigned" }
puts "never assigned: " + a.attributes.key?("note").to_s
a.note = nil
puts "assigned nil: " + a.attributes.key?("note").to_s
puts "refused: " + attempt { a.price = " 12 "; "assigned" } + " " + a.attributes.key?("price").to_s
a[:code] = "low"
puts "past its own writer: " + a.code.to_s
a.assign_attributes(price: "1.50", code: "y")
puts "assign_attributes: " + stored(a.attributes)
c = a.dup
c.price = nil
c.id = nil if c.id == a.id
puts "dup: " + [c.id.nil?, c.code, a.price.nil?, c.new_record?].inspect
d = b.dup
d.price = 1
puts "a copy's own fields: " + b.attributes.key?("price").to_s
puts "state: " + [a.new_record?, a.persisted?].inspect
puts "given its stored name: " + Crate.new(w: "4").weight.inspect
puts "110: " + FlagCast.new(v: "110").v.inspect
puts "held in UTC: " + MomentCast.new(v: Time.new(2026, 12, 30, 1, 0, 0, "+02:00")).attributes["v"].utc?.to_s
puts "ids in a list: " + shown(RefCast.new(v: [HEX, "", nil, "abc"]).v)
puts "ids in a hash: " + shown(RefCast.new(v: { "$oid" => HEX }).v) + " " + shown(RefCast.new(v: { "a" => HEX }).v)
puts "not an id: " + attempt { shown(RefCast.new(v: { "$oid" => "abc" }).v) }
[[2026, 2], [2026, 12, 30, 1, 2, 3.25], [2026, 13]].each { |parts| puts "parts: " + shown(MomentCast.new(v: parts).v) }
ActiveSupport.use_zone("America/Chicago") do
  ["2026-12-30", "2026-12-30T22:20:30-05:00", Date.new(2026, 7, 30), [2026, 12, 30, 1], 1_798_596_030, Time.utc(2026, 12, 30, 3)].each do |v|
    moment = MomentCast.new(v: v)
    puts "in a zone: " + shown(moment.v) + " " + stored(moment.attributes["v"]) + " " + shown(StampCast.new(v: v).v) + " " + shown(DayCast.new(v: v).v)
  end
end
sent = { "shipment" => { "name" => "coal", "weight_tons" => "12", "hazardous" => "0", "rate" => "" } }
s = Shipment.from_params(ShipmentParams.from_raw(sent))
puts "form: " + stored(s.attributes) + " " + s.valid?.to_s
sent = { "shipment" => { "name" => "ore", "cargo" => "iron", "hazardous" => "1", "rate" => "2" } }
attempt { s.update_from_shipment_params(ShipmentParams.from_raw(sent)) }
puts "form, again: " + stored(s.attributes)
puts "texts: " + Parcels.texts(Parcel.new(due: "2026-12-30T10:20:30.123456+02:00", at: "2026-01-02 03:04:05", day: "2026-12-30")).inspect
puts "no texts: " + Parcels.texts(Parcel.new).inspect
"#;

/// Mongoid 9.1.1 prints the same for this program, but for these lines: it keeps the `nope` that no field is
/// declared for, where a document here has nowhere to, and `form` and `texts` are this compiler's own.
const ACCESSED: &str = r#"new: {_id: objectId <id>, w: int32 3, tags: [string "new", string "it's"], extra: {k: [int32 1, null]}, code: string "X", label: string "X!", fragile: bool false} h
ids: [true, false, true]
id given: ["64b7f0c2a1d3e4f5a6b7c8d9", "64b7f0c2a1d3e4f5a6b7c8d9"]
id assigned: ObjectId 64b7f0c2a1d3e4f5a6b7c8d9 ObjectId 64b7f0c2a1d3e4f5a6b7c8d9 ObjectId 64b7f0c2a1d3e4f5a6b7c8d9
a default is each document's own: ["new", "it's"]
stored name: [7, 7, 7, 7]
alias: [8, 8, 10]
[]= stored name: 9
[]= alias: 10 int32 10
predicates: [true, true, true, true, true, false, false, true]
unknown: nil raises Mongoid::Errors::UnknownAttribute
never assigned: false
assigned nil: true
refused: raises BSON::Error::InvalidDecimal128String false
past its own writer: low
assign_attributes: {_id: objectId <id>, w: int32 10, tags: [string "new", string "it's", string "more"], extra: {k: [int32 1, null]}, code: string "Y", label: string "X!", fragile: bool false, note: null, price: decimal 1.50}
dup: [false, "Y", false, true]
a copy's own fields: false
state: [true, false]
given its stored name: 4
110: true
held in UTC: true
ids in a list: [ObjectId 64b7f0c2a1d3e4f5a6b7c8d9, "abc"]
ids in a hash: ObjectId 64b7f0c2a1d3e4f5a6b7c8d9 {"a" => ObjectId 64b7f0c2a1d3e4f5a6b7c8d9}
not an id: raises BSON::Error::InvalidObjectId
parts: Time 2026-02-01T00:00:00.000000Z
parts: Time 2026-12-30T01:02:03.250000Z
parts: nil
in a zone: Time 2026-12-30T00:00:00.000000-06:00 date 2026-12-30T06:00:00.000000Z DateTime 2026-12-30T00:00:00.000000-06:00 Date 2026-12-30
in a zone: Time 2026-12-30T21:20:30.000000-06:00 date 2026-12-31T03:20:30.000000Z DateTime 2026-12-30T21:20:30.000000-06:00 Date 2026-12-30
in a zone: Time 2026-07-30T00:00:00.000000-05:00 date 2026-07-30T05:00:00.000000Z DateTime 2026-07-30T00:00:00.000000-05:00 Date 2026-07-30
in a zone: Time 2026-12-30T01:00:00.000000-06:00 date 2026-12-30T07:00:00.000000Z DateTime 2026-12-30T01:00:00.000000-06:00 Date 2026-12-30
in a zone: Time 2026-12-29T20:00:30.000000-06:00 date 2026-12-30T02:00:30.000000Z DateTime 2026-12-29T20:00:30.000000-06:00 Date 2026-12-29
in a zone: Time 2026-12-29T21:00:00.000000-06:00 date 2026-12-30T03:00:00.000000Z DateTime 2026-12-29T21:00:00.000000-06:00 Date 2026-12-30
form: {_id: objectId <id>, name: string "coal", weight_tons: int32 12, hazardous: bool false, rate: null} false
form, again: {_id: objectId <id>, name: string "ore", weight_tons: int32 12, hazardous: bool true, rate: double 2.0, cargo: string "iron"}
texts: ["2026-12-30 08:20:30.123456", "2026-01-02 03:04:05.000000", "2026-12-30"]
no texts: [nil, nil, nil]
"#;

/// The recording script's own `ruby` and `stored`, which wrote what is compared.
const HELPERS: &str = r##"HEX = "64b7f0c2a1d3e4f5a6b7c8d9"

def shown(value)
  case value
  when Time then "Time " + value.iso8601(6)
  when DateTime then "DateTime " + value.iso8601(6)
  when Date then "Date " + value.iso8601
  when BigDecimal then "BigDecimal " + value.to_s("F")
  when BSON::ObjectId then "ObjectId " + value.to_s
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when Hash then "{" + value.map { |k, v| k.inspect + " => " + shown(v) }.join(", ") + "}"
  else value.inspect
  end
end

def stored(value, key = "")
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + stored(v, k.to_s) }.join(", ") + "}"
  when Array then "[" + value.map { |v| stored(v) }.join(", ") + "]"
  when String then "string " + value.inspect
  when Integer then value.bit_length > 63 ? "(past int64)" : (value.bit_length < 32 ? "int32 " : "int64 ") + value.to_s
  when Float then "double " + value.to_s
  when BSON::Decimal128 then "decimal " + value.to_s
  when true, false then "bool " + value.to_s
  when nil then "null"
  # BSON has milliseconds.
  when Time then "date " + value.strftime("%Y-%m-%dT%H:%M:%S.%3N") + (value.utc? ? "000Z" : " not in UTC")
  when BSON::ObjectId then "objectId " + (key == "_id" && value.to_s != HEX ? "<id>" : value.to_s)
  when Symbol then "symbol " + value.inspect
  else value.class.to_s + " " + value.inspect
  end
end

def attempt
  yield
rescue StandardError => e
  "raises " + e.class.to_s
end
"##;

#[test]
fn documents_on_cruby() {
    let test = "documents_on_cruby";
    let gem = Command::new("ruby").args(["-e", "require 'mongo'; require 'sqlite3'"]).output();
    if !gem.is_ok_and(|out| out.status.success()) {
        return missing(test, "this Ruby can't require the mongo and sqlite3 gems");
    }
    let (tree, errors) = app().emit(BuildTarget::Ruby);
    unsaved_only(&errors);
    std::fs::write(tree.join("contract.rb"), program(false)).expect("write contract.rb");
    let ran = Command::new("ruby").arg("contract.rb").env("TZ", "UTC").env("BLOG_DB", ":memory:").env("RAILS_ENV", "test").current_dir(&*tree).output();
    compare(&printed("ruby contract.rb", &ran.expect("ruby")), false);
}

#[test]
fn documents_on_spinel() {
    let test = "documents_on_spinel";
    let compiler = std::env::var("SPINEL").unwrap_or_else(|_| "spinel".into());
    if !Command::new(&compiler).arg("--version").output().is_ok_and(|out| out.status.success()) {
        return missing(test, &format!("{compiler} can't be run"));
    }
    let (tree, errors) = app().emit(BuildTarget::Spinel);
    unsaved_only(&errors);
    let Some(driver) = spinel_mongo(test, &tree) else { return };
    std::fs::write(tree.join("contract.rb"), program(true)).expect("write contract.rb");
    let compiled = Command::new(&compiler)
        .arg("-I")
        .arg(&driver)
        .args(["--rbs", ".", "contract.rb", "-o", "contract"])
        .current_dir(&*tree)
        .output()
        .expect("spawn spinel");
    printed("spinel contract.rb", &compiled);
    let ran = Command::new(tree.join("contract")).env("TZ", "UTC").env("RAILS_ENV", "test").current_dir(&*tree).output();
    compare(&printed("./contract", &ran.expect("run the compiled program")), true);
}

/// Every recorded line is asked about, but for the step that gives `new` a block, which is refused.
#[test]
fn the_recordings_are_read_in_full() {
    let sections: Vec<&str> = CASTS.lines().filter_map(|l| l.strip_prefix("== ")).collect();
    assert_eq!(sections, TYPES.map(|(ty, _)| ty));
    assert_eq!(casts().len(), CASTS.lines().filter(|l| l.contains(" -> ")).count() - sections.len());
    let steps: Vec<&str> = recorded_steps().into_iter().map(|(name, _)| name).filter(|name| *name != "a block").collect();
    assert_eq!(steps, STEPS.map(|(name, _)| name));
}

#[test]
fn a_block_given_to_new_is_refused() {
    let service = "class Loader\n  def run\n    Wagon.new(tons: 1) { |w| w.name = \"a\" }\n  end\nend\n";
    let errors = app().write("app/services/loader.rb", service).check_errors();
    assert!(errors.iter().any(|e| e.contains("a block given to `new` of a document")), "{errors:?}");
}

/// Those that can't answer as Mongoid's do yet.
#[test]
fn some_validations_are_refused_by_name() {
    let model = "class Berth\n  include Mongoid::Document\n  field :code, type: String\n  attr_accessor :size\n  \
                 validates :code, uniqueness: true\n  validates :size, numericality: true\nend\n";
    let errors = app().write("app/models/berth.rb", model).check_errors();
    for expected in ["`code` of Berth: `uniqueness:` asks the database", "`size` of Berth: `numericality:` of what is no field"] {
        assert!(errors.iter().any(|e| e.contains("Mongoid validation") && e.contains(expected)), "{expected}: {errors:#?}");
    }
}

/// The tiny-mongoid fixture with the models above.
fn app() -> emit_and_run::Overlay {
    fn add(mut app: emit_and_run::Overlay, root: &Path, dir: &Path) -> emit_and_run::Overlay {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).expect("read the fixture").map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            app = if path.is_dir() {
                add(app, root, &path)
            } else {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                app.write_bytes(&relative, &std::fs::read(&path).unwrap())
            };
        }
        app
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/tiny-mongoid");
    let mut app = add(emit_and_run::empty_app(), &fixture, &fixture);
    for (ty, model) in TYPES {
        let source = format!("class {model}\n  include Mongoid::Document\n  field :v, type: {ty}\nend\n");
        app = app.write(&format!("app/models/{}.rb", model.replace("Cast", "_cast").to_lowercase()), &source);
    }
    for source in MODELS.split_inclusive("\nend\n") {
        let source = source.trim_start();
        let name = source.trim_start_matches("class ").lines().next().unwrap().to_lowercase();
        app = app.write(&format!("app/models/{name}.rb"), source);
    }
    app.write("app/models/wagon.rb", WAGON).write("app/models/crate.rb", CRATE).write("app/services/crates.rb", CRATES)
}

/// The app's errors are the ones every document model has.
fn unsaved_only(errors: &[String]) {
    let other: Vec<&String> = errors.iter().filter(|e| !e.contains("not saved or loaded yet")).collect();
    assert!(other.is_empty(), "{other:#?}");
    assert!(!errors.is_empty(), "nothing says that a document isn't saved");
}

fn program(spinel: bool) -> String {
    let mut out = format!("require_relative \"boot\"\n{HELPERS}");
    for (ty, model) in TYPES {
        out += &format!(
            "def {}(value)\n  doc = {model}.new(v: value)\n  shown(doc.v) + \" | \" + stored(doc.attributes[\"v\"])\n\
             rescue StandardError => e\n  \"raises \" + e.class.to_s\nend\n",
            model.to_lowercase()
        );
        for cast in casts().iter().filter(|c| c.ty == ty && !(spinel && c.input == TOO_BIG)) {
            out += &format!("puts {}({})\n", model.to_lowercase(), literal(cast.input));
        }
    }
    for (_, step) in STEPS {
        out += &format!("puts attempt {{ stored(({step}).attributes) }}\n");
    }
    out + ACCESSORS + CHECKS
}

/// The program's output, against the recordings line by line.
fn compare(printed: &str, spinel: bool) {
    let mut lines = printed.lines();
    let mut wrong = Vec::new();
    let mut check = |what: String, expected: &str| {
        let found = lines.next().unwrap_or("(nothing)");
        // An Integer past int64 is the driver's to refuse, when the document is saved.
        let found = found.strip_suffix(PAST_INT64).unwrap_or(found);
        if found != expected {
            wrong.push(format!("{what}\n  expected {expected}\n  found    {found}"));
        }
    };
    for cast in casts().iter().filter(|c| !(spinel && c.input == TOO_BIG)) {
        let raises = spinel && SPINEL_RAISES.contains(&(cast.ty, cast.input));
        let expected = if raises { "raises RangeError".to_string() } else { cast.expected() };
        check(format!("{} {}", cast.ty, cast.input), &expected);
    }
    for (name, insert) in recorded_steps().iter().filter(|(name, _)| *name != "a block") {
        check(format!("step {name}"), insert);
    }
    for (i, line) in ACCESSED.lines().enumerate() {
        check(format!("accessors, line {}", i + 1), line);
    }
    for (i, line) in CHECKED.lines().enumerate() {
        check(format!("checks.expected:{}", i + 1), line);
    }
    let rest: Vec<&str> = lines.collect();
    assert!(wrong.is_empty() && rest.is_empty(), "{} differ:\n{}\nmore: {rest:?}", wrong.len(), wrong.join("\n"));
}

struct Cast {
    ty: &'static str,
    input: &'static str,
    attribute: &'static str,
    stored: Option<&'static str>,
}

impl Cast {
    /// The emitted reader's Time is a plain one, at the zone's offset, where Mongoid's is a TimeWithZone.
    fn expected(&self) -> String {
        let attribute = self.attribute.replace("ActiveSupport::TimeWithZone", "Time");
        match self.stored {
            Some(stored) => format!("{attribute} | {stored}"),
            None => attribute,
        }
    }
}

fn casts() -> Vec<Cast> {
    let (mut ty, mut out) = ("", Vec::new());
    for line in CASTS.lines() {
        if let Some(section) = line.strip_prefix("== ") {
            ty = section;
        } else if let Some((input, recorded)) = line.split_once(" -> ").filter(|(input, _)| *input != "input") {
            let mut parts = recorded.split(" | ");
            let (attribute, stored) = (parts.next().unwrap(), parts.next());
            let stored = stored.filter(|s| !s.starts_with("raises"));
            out.push(Cast { ty, input, attribute, stored });
        }
    }
    out
}

/// Each step's name, and the document its insert sent, without the timestamps that a save writes last.
fn recorded_steps() -> Vec<(&'static str, String)> {
    let section = WRITES.split("\n== ").find(|s| s.starts_with("order of an insert's fields")).expect("the section");
    let lines: Vec<&str> = section.lines().skip(2).filter(|l| !l.is_empty()).collect();
    let mut out: Vec<(&str, String)> = Vec::new();
    for line in lines {
        if let Some(insert) = line.strip_prefix("  insert ") {
            out.last_mut().expect("a step").1 = insert.replace(", updated_at: date <now>", "").replace(", created_at: date <now>", "");
        } else {
            let (name, raised) = line.split_once(':').expect("a step's name");
            out.push((name, raised.trim().to_string()));
        }
    }
    out
}

/// A recorded input as Ruby: `inspect` wrote it, but for the classes it named.
fn literal(input: &str) -> String {
    const NAMED: [&str; 7] = ["ActiveSupport::TimeWithZone ", "DateTime ", "Time ", "Date ", "BigDecimal ", "ObjectId ", "NaN"];
    if let Some(name) = NAMED.iter().find(|name| input.starts_with(**name)) {
        let rest = &input[name.len()..];
        let end = rest.find([',', ']', '}']).unwrap_or(rest.len());
        let (text, after) = rest.split_at(end);
        let value = match name.trim_end() {
            "NaN" => "0.0 / 0.0".to_string(),
            "BigDecimal" => format!("BigDecimal({text:?})"),
            "ObjectId" => format!("BSON::ObjectId.from_string({text:?})"),
            "Date" => format!("Date.iso8601({text:?})"),
            class => moment(class, text),
        };
        return value + &literal(after);
    }
    if input == "Infinity" {
        return "1.0 / 0.0".to_string();
    }
    if let Some(quoted) = input.strip_prefix('"') {
        let end = quoted.find('"').expect("a closing quote") + 1;
        return format!("\"{}{}", &quoted[..end], literal(&quoted[end..]));
    }
    let mut chars = input.chars();
    chars.next().map_or_else(String::new, |c| c.to_string() + &literal(chars.as_str()))
}

/// `2026-12-30T10:20:30.500000+02:00`
fn moment(class: &str, text: &str) -> String {
    let part = |from: usize, to: usize| text[from..to].trim_start_matches('0').parse::<i64>().unwrap_or(0);
    let (date, time) = ((part(0, 4), part(5, 7), part(8, 10)), (part(11, 13), part(14, 16)));
    let micros = part(17, 19) * 1_000_000 + part(20, 26);
    let zone = if &text[26..] == "Z" { "+00:00" } else { &text[26..] };
    let at = format!("{}, {}, {}, {}, {}", date.0, date.1, date.2, time.0, time.1);
    match class {
        "DateTime" => format!("DateTime.new({at}, Rational({micros}, 1000000), {zone:?})"),
        _ if zone == "+00:00" => format!("Time.utc({at}, {}, {})", micros / 1_000_000, micros % 1_000_000),
        _ => format!("Time.new({at}, {}, {zone:?})", micros / 1_000_000),
    }
}

fn printed(what: &str, out: &Output) -> String {
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{what}: {}\n{stdout}{stderr}", out.status);
    stdout.into_owned()
}

/// A checkout of spinel-mongo at SPINEL_MONGO_REF, beside the emitted tree.
fn spinel_mongo(test: &str, tree: &Path) -> Option<PathBuf> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (Some(repo), Some(version)) = (var("SPINEL_MONGO_REPO"), var("SPINEL_MONGO_REF")) else {
        missing(test, "SPINEL_MONGO_REPO and SPINEL_MONGO_REF don't name the driver");
        return None;
    };
    let dir = tree.join("spinel-mongo");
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

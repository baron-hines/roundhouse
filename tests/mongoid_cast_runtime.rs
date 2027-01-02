//! What a Mongoid document's fields make of the values given to them, on
//! both runtimes that have documents.
//!
//! `tests/mongoid_oracle/` holds what Mongoid 9.1.1 did on a real server,
//! copied from freighthouse's `flatcar/test/mongoid_oracle`. One emitted app
//! is given the same values, on CRuby with the `mongo` gem and compiled by
//! Spinel with spinel-mongo, and each must answer as recorded:
//!
//! - `casts.expected`: what each type's reader answers, and what the document
//!   holds. `read back`, after a load, is for `mongoid_codec_runtime.rs`.
//! - `writes.expected`, its first section: the fields of a new document, in
//!   the order an insert writes them.
//!
//! `tests/mongoid_documents/` holds more questions, put to both the same way:
//! `checks.expected` is what `checks.rb` printed for the same models with
//! Mongoid 9.1.1 and mongo 2.26.0, on a host in UTC. Record it again rather
//! than edit it.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.3 \
//!   cargo test --test mongoid_cast_runtime
//!
//! No server is needed. Without the gem, Spinel or the two SPINEL_MONGO
//! variables a test says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED
//! set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use mongoid_documents::{casts, documents_app, literal, on_cruby, on_spinel, on_this_ruby, recorded_steps, CASTS, HELPERS, SPINEL_RAISES, STEPS, TOO_BIG, TYPES};

/// What `stored` prints for an Integer that BSON has no type for.
const PAST_INT64: &str = " | (past int64)";

const MODELS: &str = include_str!("mongoid_documents/models.rb");
const CHECKS: &str = include_str!("mongoid_documents/checks.rb");
const CHECKED: &str = include_str!("mongoid_documents/checks.expected");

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
# Not a name it would be saved with: this program has no server.
sent = { "shipment" => { "name" => "", "cargo" => "iron", "hazardous" => "1", "rate" => "2" } }
saved = s.update_from_shipment_params(ShipmentParams.from_raw(sent))
puts "form, again: " + stored(s.attributes) + " " + saved.to_s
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
form, again: {_id: objectId <id>, name: string "", weight_tons: int32 12, hazardous: bool true, rate: double 2.0, cargo: string "iron"} false
texts: ["2026-12-30 08:20:30.123456", "2026-01-02 03:04:05.000000", "2026-12-30"]
no texts: [nil, nil, nil]
"#;

#[test]
fn documents_on_cruby() {
    if let Some(printed) = on_cruby("documents_on_cruby", app(), &program(false)) {
        compare(&printed, false);
    }
}

#[test]
fn documents_on_spinel() {
    if let Some(printed) = on_spinel("documents_on_spinel", app(), &program(true)) {
        compare(&printed, true);
    }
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
    let model = "class Berth\n  include Mongoid::Document\n  field :code, type: String\n  field :dock, type: String\n  field :quay, type: String\n  \
                 attr_accessor :size\n  validates :code, uniqueness: { case_sensitive: false }\n  \
                 validates :dock, uniqueness: { conditions: -> { where(size: 1) } }\n  validates :quay, uniqueness: { scope: :size }\n  \
                 validates :size, numericality: true\nend\n";
    let errors = app().write("app/models/berth.rb", model).check_errors();
    for expected in [
        "`code` of Berth: `uniqueness:` with `case_sensitive: false`",
        "`dock` of Berth: `uniqueness:` with `conditions:`",
        "`quay` of Berth: `uniqueness:` of what is no field",
        "`size` of Berth: `numericality:` of what is no field",
    ] {
        assert!(errors.iter().any(|e| e.contains("Mongoid validation") && e.contains(expected)), "{expected}: {errors:#?}");
    }
}

/// The tiny-mongoid fixture with the models above.
fn app() -> emit_and_run::Overlay {
    let mut app = documents_app();
    for source in MODELS.split_inclusive("\nend\n") {
        let source = source.trim_start();
        let name = source.trim_start_matches("class ").lines().next().unwrap().to_lowercase();
        app = app.write(&format!("app/models/{name}.rb"), source);
    }
    app.write("app/models/crate.rb", CRATE).write("app/services/crates.rb", CRATES)
}

/// Each step without what the save writes last, the timestamps.
fn unsaved_steps() -> Vec<(&'static str, String)> {
    let unsaved = |insert: String| insert.replace(", updated_at: date <now>", "").replace(", created_at: date <now>", "");
    recorded_steps().into_iter().map(|(name, insert)| (name, unsaved(insert))).collect()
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
        let expected = if spinel { expected.to_string() } else { on_this_ruby(&what, expected.to_string()) };
        if found != expected {
            wrong.push(format!("{what}\n  expected {expected}\n  found    {found}"));
        }
    };
    for cast in casts().iter().filter(|c| !(spinel && c.input == TOO_BIG)) {
        let raises = spinel && SPINEL_RAISES.contains(&(cast.ty, cast.input));
        let expected = if raises { "raises RangeError".to_string() } else { cast.expected() };
        check(format!("{} {}", cast.ty, cast.input), &expected);
    }
    for (name, insert) in unsaved_steps().iter().filter(|(name, _)| *name != "a block") {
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

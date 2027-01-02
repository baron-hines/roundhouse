//! The BSON a Mongoid document is written as, and the record it is read
//! into, on both runtimes that have documents.
//!
//! One emitted app encodes and decodes with the codecs generated for its
//! models (`src/lower/mongoid_codec.rs`), on CRuby with the `mongo` gem and
//! compiled by Spinel with spinel-mongo. It prints the bytes, and they must
//! be Mongoid 9.1.1's, as `tests/mongoid_oracle/` has them:
//!
//! - `census.txt`, copied from spinel-mongo's `test/mongoid`: every command
//!   Mongoid sent for a Shipment. Its inserts are encoded, byte for byte,
//!   then decoded and encoded again.
//! - `casts.expected`: what each type stores, and `read back`, what its
//!   reader answers after a load.
//! - `writes.expected`: an insert's fields in order, and int32 or int64.
//! - `bytes.expected`: the bytes of decimals, lists and documents, new and
//!   once loaded.
//! - `loads.expected`: what a field reads from a value of another type.
//!
//!   SPINEL_MONGO_REPO=https://github.com/baron-hines/spinel-mongo SPINEL_MONGO_REF=v0.3.3 \
//!   cargo test --test mongoid_codec_runtime
//!
//! No server is needed, but CRuby needs the `bcrypt` gem beside `mongo`. Without `mongo`, Spinel or the two SPINEL_MONGO
//! variables a test says so and passes; with ROUNDHOUSE_MONGO_TEST_REQUIRED
//! set it fails (tests/support/mongo_probe.rs).

#[path = "support/emit_and_run.rs"]
mod emit_and_run;
#[path = "support/mongo_probe.rs"]
mod mongo_probe;
#[path = "support/mongoid_documents.rs"]
mod mongoid_documents;

use roundhouse::project::BuildTarget;

use mongoid_documents::{casts, documents_app, literal, on_cruby, on_spinel, on_this_ruby, recorded_steps, HELPERS, STEPS, TOO_BIG, TYPES, WRITES};

const CENSUS: &str = include_str!("mongoid_oracle/census.txt");
const BYTES: &str = include_str!("mongoid_oracle/bytes.expected");
const LOADS: &str = include_str!("mongoid_oracle/loads.expected");

/// The census's Shipment, but for its relations: `train` is the field it is stored in.
const CONSIGNMENT: &str = r#"class Consignment
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :cargo, type: String
  field :weight_tons, type: Integer
  field :hazardous, type: Mongoid::Boolean, default: false
  field :rate, type: Float
  field :departs_at, type: Time
  field :arrives_at, type: DateTime
  field :packed_on, type: Date
  field :depot_id, type: BSON::ObjectId
  field :tags, type: Array
  field :manifest, type: Hash
  field :wb, as: :waybill, type: String, default: -> { "WB-0" }
  field :price, type: BigDecimal
  field :train_id, type: BSON::ObjectId
end
"#;

/// The census's inserts of a Shipment, each by its step, and the call it was made with.
const INSERTS: [(&str, &str); 14] = [
    (
        "create_every_type",
        r#"Consignment.new(name: "Coal", cargo: "anthracite", weight_tons: 120, hazardous: true, rate: 12.5, departs_at: Time.utc(2026, 2, 3, 4, 5, 6, 789999), arrives_at: DateTime.new(2026, 2, 4, 5, 6, 7), packed_on: Date.new(2026, 2, 1), depot_id: BSON::ObjectId.from_string("650000000000000000000006"), tags: ["bulk", 7, nil], manifest: { "wagons" => 12, "crew" => { "lead" => "Ada" } }, waybill: "WB-1", train_id: "650000000000000000000001")"#,
    ),
    ("create_defaults", r#"Consignment.new(name: "Steel", train_id: "650000000000000000000001")"#),
    ("create_explicit_nil", r#"Consignment.new(name: "Grain", cargo: nil, rate: nil, train_id: "650000000000000000000002")"#),
    ("create_out_of_order", r#"Consignment.new(rate: 1.5, cargo: "oats", name: "Oats", train_id: "650000000000000000000002")"#),
    (
        "create_from_form",
        r#"Consignment.new("name" => "Hay", "cargo" => "", "weight_tons" => "", "hazardous" => "0", "rate" => "", "train_id" => "650000000000000000000002")"#,
    ),
    ("create_int64", r#"Consignment.new(name: "Ore", weight_tons: 2**31, train_id: "650000000000000000000002")"#),
    ("create_int32_max", r#"Consignment.new(name: "Sand", weight_tons: 2**31 - 1, train_id: "650000000000000000000002")"#),
    ("create_by_train_id", r#"Consignment.new(name: "Salt", weight_tons: 5, train_id: "650000000000000000000002")"#),
    ("destroy", r#"Consignment.new(name: "Spare", train_id: "650000000000000000000002")"#),
    ("delete", r#"Consignment.new(name: "Scrap", train_id: "650000000000000000000002")"#),
    ("has_many_create", r#"Consignment.new(name: "Tin", train_id: "650000000000000000000004")"#),
    ("has_many_push", r#"c = Consignment.new(name: "Zinc"); c.train_id = "650000000000000000000004"; c"#),
    ("decimal_create", r#"Consignment.new(name: "Gold", price: BigDecimal("1234.50"), train_id: "650000000000000000000001")"#),
    (
        "later_assign_after_new",
        r#"c = Consignment.new(name: "Iron", train_id: "650000000000000000000044"); c.cargo = "ingots"; c.depot_id = "650000000000000000000046"; c"#,
    ),
];

/// The fixture's own Shipment, with those of the same fields it declares. `hazardous` has no default there.
const FIXTURE_INSERTS: [(&str, &str); 8] = [
    ("create_every_type", r#"Shipment.new(name: "Coal", cargo: "anthracite", weight_tons: 120, hazardous: true, rate: 12.5)"#),
    ("create_defaults", r#"Shipment.new(name: "Steel")"#),
    ("create_explicit_nil", r#"Shipment.new(name: "Grain", cargo: nil, rate: nil)"#),
    ("create_out_of_order", r#"Shipment.new(rate: 1.5, cargo: "oats", name: "Oats")"#),
    ("create_from_form", r#"Shipment.new("name" => "Hay", "cargo" => "", "weight_tons" => "", "hazardous" => "0", "rate" => "")"#),
    ("create_int64", r#"Shipment.new(name: "Ore", weight_tons: 2**31)"#),
    ("create_int32_max", r#"Shipment.new(name: "Sand", weight_tons: 2**31 - 1)"#),
    ("later_assign_after_new", r#"s = Shipment.new(name: "Iron"); s.cargo = "ingots"; s"#),
];

/// The time a save writes in the steps of `writes.expected`, which its bytes cut to the millisecond.
const NOW: &str = "Time.utc(2026, 12, 31, 1, 2, 3, 456999)";
const NOW_STORED: &str = "2026-12-31T01:02:03.456000Z";

/// What the recordings have no line for: a model's own writer, callback and defaults, and what a program does to a
/// document it loaded.
const BARREL: &str = r#"class Barrel
  include Mongoid::Document
  field :code, type: String
  field :w, as: :weight, type: Integer, default: 3
  field :grade, type: String, default: "A"
  field :label, type: String, default: -> { code.to_s + "!" }
  field :sealed, type: Mongoid::Boolean, default: false
  field :tags, type: Array, default: ["new"]
  field :extra, type: Hash
  field :price, type: BigDecimal
  attr_accessor :seen
  validates :weight, numericality: true, allow_nil: true
  after_initialize :note

  def code=(value)
    super(value.to_s.upcase)
  end

  def note
    self.seen = seen.to_s + code.to_s + " " + persisted?.to_s + ";"
  end
end
"#;

/// Fields by the names of variables the runtime (`@_save_halted`) and the model have.
const LOCKER: &str = r#"class Locker
  include Mongoid::Document
  field :_save_halted, type: Array
  field :owner, type: String
  validates :owner, presence: true

  def note
    @owner ||= "a note"
  end
end
"#;

/// Read as JSON, which on CRuby finds a field by its variable.
const SLIP: &str = r#"class Slip
  include Mongoid::Document
  field :name, type: String
  field :n, type: Integer
  field :rate, type: Float
  field :at, type: Time
  field :day, type: Date
  field :tags, type: Array
  field :ok, type: Mongoid::Boolean, default: false
  field :none, type: String
end
"#;

/// Its digest is a field.
const ACCOUNT: &str = r#"class Account
  include Mongoid::Document
  include ActiveModel::SecurePassword
  field :email, type: String
  field :password_digest, type: String
  has_secure_password
end
"#;

/// The digest is stored by another name, and the model has a writer of its own.
const MEMBER: &str = r#"class Member
  include Mongoid::Document
  include ActiveModel::SecurePassword
  field :pwd, as: :password_digest, type: String
  has_secure_password validations: false

  def password=(value)
    super(value.to_s.strip)
  end
end
"#;

/// Accessors by the names of fields, which take the place of the fields' own.
const LEDGER: &str = r#"class Ledger
  include Mongoid::Document
  field :memo, type: String
  field :note, type: String
  field :tags, type: Array
  attr_reader :memo
  attr_accessor :note

  def scribble(text)
    @memo = text
  end

  def add(tag)
    # Not `||=`, whose C for `[]` gcc refuses from Spinel.
    self.tags = [] if tags.nil?
    tags.push(tag)
  end
end
"#;

/// An accessor by one of a field's two names, which leaves the other.
const TIN: &str = r#"class Tin
  include Mongoid::Document
  field :al, as: :long, type: String
  attr_accessor :long
end
"#;
const CAN: &str = r#"class Can
  include Mongoid::Document
  field :al, as: :long, type: String
  attr_accessor :al
end
"#;

/// The macro's name as a String.
const VAULT: &str = r#"class Vault
  include Mongoid::Document
  include ActiveModel::SecurePassword
  field :pin_digest, type: String
  has_secure_password "pin", validations: false
end
"#;

/// The app's own code, which the compiler types and rewrites.
const BARRELS: &str = r#"class Barrels
  def self.filtered(barrel)
    some = barrel.extra.select { |key, value| key == "a" || value.nil? }
    rest = barrel.extra.reject { |key, value| value == 1 }
    [some, rest, some["a"], rest["c"]["d"], barrel.extra]
  end

  def self.there(barrel, moment, day)
    [barrel.w?, barrel.weight?, barrel.sealed?, barrel.price?, moment.v?, day.v?, barrel.label?, barrel.grade?, barrel.extra?]
  end

  # Mongoid's answers a plain Hash here, so this is Roundhouse's own.
  def self.by_symbol(barrel)
    some = barrel.extra.select { |_, value| value == 1 }
    rest = barrel.extra.reject { |_, value| value == 1 }
    [some[:a], rest[:c][:d]]
  end

  def self.changed(barrel)
    barrel.changed.sort
  end

  def self.before_cast(ledger)
    [ledger.read_attribute_before_type_cast("memo"), ledger.read_attribute_before_type_cast(:nope)]
  end

  def self.given(record, names)
    names.map { |name| record.read_attribute_before_type_cast(name) }
  end

  def self.weighed
    barrel = Barrel.new(code: "x")
    barrel["w"] = "abc"
    [barrel.valid?, barrel.errors.to_a, barrel["w"], barrel.has_attribute?("w"), barrel.has_attribute?("weight"),
     barrel.read_attribute_before_type_cast("w"), barrel.read_attribute_before_type_cast("weight")]
  end

  def self.unlocks?(vault, pin)
    vault.authenticate_pin(pin) ? true : false
  end

  def self.json(slip)
    slip.to_json
  end

  def self.json_but_id(slip)
    slip.to_json(except: [:id, :_id])
  end

  def self.json_of_one(slip)
    slip.to_json(only: [:name])
  end

  def self.json_of_a_list
    [Slip.new(name: "c", n: 1)].to_json(only: [:name, :day])
  end

  def self.hash_but_id(slip)
    slip.serializable_hash(except: [:id, :_id])
  end

  def self.hash_of(slip)
    slip.serializable_hash(only: [:n, :day, :ok])
  end

  def self.hash_of_all(slip)
    slip.serializable_hash
  end

  def self.opens?(account, password)
    account.authenticate(password) ? true : false
  end

  def self.member?(member, password)
    member.authenticate(password) ? true : false
  end
end
"#;

/// Only on CRuby: the compiler refuses `as_json` for Spinel, where a list of records whose class it can't tell drops
/// the options of its `to_json`.
const AS_JSON: &str = r#"class AsJson
  def self.but_id(slip)
    slip.as_json(except: [:id, :_id])
  end

  def self.of(slip)
    slip.as_json(only: [:name, "at", :none])
  end

  def self.with_methods(slip)
    slip.as_json(only: :name, methods: [:n, :nothing_of_the_kind])
  end

  def self.text_of_all(slip)
    [slip].to_json(only: [:name])
  end
end
"#;

const LOADED: &str = r#"stored = { "_id" => BSON::ObjectId.from_string(HEX), "legacy" => { "x" => [1, nil] }, "code" => "low", "w" => "7", "price" => BSON::Decimal128.new("2.5"), "old" => BSON::Decimal128.new("3.5") }
b = Barrel.__from_bson_document(BSON.decode(BSON.encode(stored)))
puts "read: " + [b.code, b.weight, b.w, b[:w], b.grade, b.label, b.sealed, b.tags].inspect
puts "of no field: " + shown(b["legacy"]) + " " + shown(b[:old]) + " " + shown(b["nope"])
puts "state: " + [b.persisted?, b.new_record?, b.id.to_s, b.seen].inspect
puts "as it came: " + hex(b)
b["legacy"]["x"].push(2)
puts "changed in place: " + hex(b)
c = b.dup
puts "a copy: " + [c.new_record?, c.id == b.id, c.weight, c.attributes["w"], c.code].inspect + " " + shown(c["legacy"])
puts "its order: " + c.attributes.keys.inspect
c["legacy"]["x"].push(3)
puts "by a path: " + [b["legacy.x.2"], b["legacy.x"], b["legacy.y"], b.has_attribute?("legacy")].inspect
b.weight = "8"
b.code = nil
puts "assigned: " + hex(b)
d = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => BSON::ObjectId.from_string(HEX), "w" => nil, "grade" => nil, "tags" => nil, "sealed" => nil, "label" => nil })))
puts "nil is no default's: " + hex(d)
e = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "code" => "x", "extra" => { "a" => { "b" => 1 } } })))
puts "filtered: " + Barrels.filtered(Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "extra" => { "a" => 1, "b" => nil, "c" => { "d" => 2 } } })))).map { |v| shown(v) }.join(" ")
puts "without an id: " + [e.id.is_a?(BSON::ObjectId), e.attributes.key?("_id"), e.persisted?].inspect
puts "by either key: " + [e.extra["a"]["b"], e.extra[:a]].inspect
odd = { "_id" => "sku-1", "t" => BSON::Timestamp.new(5, 1), "bin" => BSON::Binary.new("ab"), "w" => 2**40, "label" => "", "sealed" => true, "grade" => "", "tags" => [[], {}] }
f = Barrel.__from_bson_document(BSON.decode(BSON.encode(odd)))
puts "an id of another type: " + f.id.inspect + " " + (hex(f) == BSON.encode(odd).unpack1("H*")).to_s
g = MomentCast.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "v" => Time.utc(2026, 12, 30, 3) })))
h = MomentCast.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "v" => "2026-12-30" })))
i = DayCast.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "v" => Time.utc(2026, 12, 30, 3) })))
puts "times: " + shown(g.v) + " " + shown(h.v) + " " + shown(i.v)
["7", "abc"].each do |stored_weight|
  m = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "w" => stored_weight })))
  puts "checked as stored: " + [m.weight, m.valid?, m.errors.to_a].inspect
end
o = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "w" => "abc", "sealed" => "f", "price" => "x", "code" => 5, "label" => "", "grade" => nil })))
p1 = MomentCast.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "v" => 5 })))
p2 = DayCast.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "v" => 5 })))
puts "there as stored: " + Barrels.there(o, p1, p2).inspect
o.code = "x"
puts "a writer of the model's: " + o.code + " " + hex(o)
lots = { "x" => [BSON::Decimal128.new("1.50"), { "y" => BSON::Decimal128.new("2") }] }
q = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "legacy" => lots, "w" => lots })))
puts "decimals of no field: " + shown(q["legacy"]) + " " + shown(q["legacy.x.0"]) + " " + shown(q.attributes["w"]) + " " + hex(q)
puts "by a Symbol: " + shown(q["legacy"][:x][1][:y]) + " " + shown(q.dup["legacy"][:x][1][:y])
r = Barrel.new(tags: [1], extra: { a: 1 })
r.id = HEX
r.tags.push(Date.new(2026, 1, 2), [DateTime.new(2026, 1, 2, 3, 0, 0, "+02:00")])
r.extra["d"] = { "e" => Date.new(2026, 1, 3) }
puts "days put in later: " + hex(r)
s = Locker.new(_save_halted: ["disk"], owner: "Ada")
s.id = HEX
puts "fields apart from variables: " + [s.note, s.owner, s.valid?, s._save_halted].inspect + " " + hex(s)
def sorted(hash)
  hash.to_a.sort_by { |pair| pair[0] }.map { |pair| pair[0] + ": " + shown(pair[1]) }.join(", ")
end
new_slip = Slip.new(name: "a", n: 1, rate: 2.5, at: Time.utc(2026, 1, 2, 3, 4, 5), day: Date.new(2026, 1, 2), tags: ["x", nil])
new_slip.id = 1
old_slip = Slip.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "name" => "b", "n" => 5 })))
[new_slip, old_slip].each do |slip|
  puts "to_json: " + sorted(JSON.parse(Barrels.json_but_id(slip)))
  puts "to_json, only: " + Barrels.json_of_one(slip)
  puts "as_json, a list: " + AsJson.text_of_all(slip)
  puts "as_json: " + sorted(AsJson.but_id(slip))
  puts "as_json, only: " + sorted(AsJson.of(slip))
  puts "as_json, methods: " + AsJson.with_methods(slip).inspect
  puts "serializable_hash: " + sorted(Barrels.hash_but_id(slip))
  puts "serializable_hash, only: " + sorted(Barrels.hash_of(slip))
end
puts "a list, only: " + Barrels.json_of_a_list
a1 = Account.new(email: "a@b", password: "secret", password_confirmation: "secret")
a1.id = 1
puts "a password: " + [a1.valid?, a1.password_digest.nil?, a1["password_digest"] == a1.password_digest, Barrels.opens?(a1, "secret"), Barrels.opens?(a1, "other"), a1.attributes.keys].inspect
puts "inspected: " + [a1.inspect.include?("secret"), a1.inspect.include?("password_digest: \"")].inspect
a2 = Account.__from_bson_document(BSON.decode(BSON.encode(a1.__to_bson_document)))
puts "once loaded: " + [a2.valid?, a2.password.nil?, Barrels.opens?(a2, "secret"), Barrels.opens?(a2, "other"), a2.password_digest == a1.password_digest].inspect
a2.password = ""
puts "a blank one: " + [Barrels.opens?(a2, "secret"), a2.password_digest == a1.password_digest].inspect
a2.password = "new"
a3 = Account.__from_bson_document(BSON.decode(BSON.encode(a2.__to_bson_document)))
puts "another: " + [Barrels.opens?(a3, "new"), Barrels.opens?(a3, "secret"), a3.attributes.keys].inspect
a3.password = nil
puts "none: " + [a3.password_digest, Barrels.opens?(a3, "new"), a3.valid?, a3.errors.to_a].inspect + " " + hex(a3)
a4 = Account.new(email: "a@b")
puts "never one: " + [a4.valid?, a4.errors.to_a, a4.attributes.key?("password_digest")].inspect
m1 = Member.new(password: " x ")
m2 = Member.__from_bson_document(BSON.decode(BSON.encode(m1.__to_bson_document)))
puts "by another name: " + [m1.attributes.keys, m1.password, Barrels.member?(m2, "x"), Barrels.member?(m2, " x ")].inspect
u = Ledger.new(memo: "x", note: "y")
u.id = 1
u.add(1)
puts "an accessor of the model's: " + [u.memo, u[:memo], u.note, u[:note], u.scribble("m"), u.memo, Barrels.before_cast(u)].inspect + " " + hex(u)
v1 = Tin.new(al: "l", long: "m")
v1.id = 1
puts "an accessor by a field's second name: " + [v1.al, v1.long, v1[:al], v1[:long], v1.al?].inspect + " " + hex(v1)
v2 = Can.new(al: "l", long: "m")
v2.id = 1
puts "an accessor by its stored name: " + [v2.al, v2.long, v2[:al], v2[:long], v2.long?].inspect + " " + hex(v2)
v3 = Vault.__from_bson_document(BSON.decode(BSON.encode(Vault.new(pin: "1").__to_bson_document)))
puts "a password named by a String: " + [v3.attributes.keys, Barrels.unlocks?(v3, "1"), Barrels.unlocks?(v3, "2")].inspect
w1 = Slip.new(name: 5, n: "7")
w2 = Member.new(password_digest: 5)
w2[:password_digest] = 6
w3 = Slip.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "name" => 5 })))
puts "as given: " + [Barrels.given(w1, ["name", :n, "none", :nope]), Barrels.given(w2, ["pwd", :password_digest]), Barrels.given(w3, ["name"])].inspect
puts "given by its stored name: " + Barrels.weighed.inspect
["1.50", "-0", "1E+3"].each do |digits|
  held = BSON::Decimal128.new(digits)
  w4 = Slip.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "name" => held, "n" => held, "rate" => held, "ok" => held }))).dup
  w4.id = 1
  puts "a copy of decimals: " + hex(w4)
end
puts "changed: " + Barrels.changed(Barrel.new(code: "x", extra: nil)).inspect
t = Barrel.new(tags: [])
t.id = 1
t.tags.push(Date.new(1582, 10, 15), Date.new(1582, 10, 4), Date.new(1500, 1, 1), DateTime.new(1500, 1, 1, 2, 3, 4))
puts "days before 1582-10-15: " + hex(t)
[0.0 / 0.0, 1.0 / 0.0].each do |no_integer|
  z = Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "w" => no_integer, "code" => "x" })))
  puts "no Integer: " + z.code.to_s + " " + attempt { z.weight.to_s } + ", " + attempt { z[:w].to_s } + " " + hex(z)
  z.weight = 4
  puts "assigned over it: " + z.weight.to_s + " " + hex(z)
end
puts "no UTF-8: " + attempt { hex(Barrel.new(grade: "\xFF")) } + ", " + attempt { BSON.decode(["0f00000002670003000000fffe0000"].pack("H*")).to_s }
puts "its JSON: " + Barrels.json(new_slip)
puts "its JSON, with what no field has: " + Barrels.json(Slip.__from_bson_document(BSON.decode(BSON.encode({ "zed" => nil, "_id" => 1, "legacy" => { "x" => [1, nil] }, "_type" => "Slip" }))))
puts "its Hash: " + Barrels.hash_of_all(old_slip).keys.inspect
source = BSON::Document.new({ "_id" => 1, "w" => [[1]], "tags" => [[1]], "extra" => { "a" => [1] }, "legacy" => { "x" => [1] } })
n = Barrel.__from_bson_document(source)
sent = n.__to_bson_document
[source, sent].each do |document|
  document["w"][0].push(2)
  document["tags"][0].push(2)
  document["extra"]["a"].push(2)
  document["legacy"]["x"].push(2)
end
puts "nothing shared: " + hex(n)
puts "filtered, by a Symbol: " + Barrels.by_symbol(Barrel.__from_bson_document(BSON.decode(BSON.encode({ "_id" => 1, "extra" => { "a" => 1, "c" => { "d" => 2 } } })))).inspect
cost = BSON::Decimal128.new("1.50")
[cost, [cost, [cost]], { "a" => { "b" => cost } }].each do |held|
  j = Barrel.__from_bson_document(BSON::Document.new({ "_id" => held, "old" => cost }))
  puts "a Decimal128 on either runtime: " + shown(j.id) + " " + shown(j["old"]) + " " + hex(j)
end
k = Barrel.__from_bson_document(BSON::Document.new({ "_id" => 1, "tags" => [cost, [cost]], "extra" => { "a" => [cost] } }))
puts "in a list and a document: " + shown(k.tags) + " " + shown(k.extra)
l = Barrel.__from_bson_document(BSON::Document.new({ "_id" => 1, "price" => BigDecimal("1.50") }))
puts "a BigDecimal on either runtime: " + shown(l.price) + " " + hex(l)
"#;

/// Mongoid 9.1.1 prints the same for this program, with `instantiate` and `as_document` for the two methods, down to
/// `no UTF-8`. What follows is this codec's own: Mongoid's JSON has `_id` for `id`, a field's stored name, and sorts them;
/// the gem never reads a Decimal128, nor spinel-mongo a BigDecimal.
const LOADED_PRINTS: &str = r#"read: ["low", 7, 7, 7, "A", "low!", false, ["new"]]
of no field: {"x" => [1, nil]} BigDecimal 3.5 nil
state: [true, false, "64b7f0c2a1d3e4f5a6b7c8d9", "low true;"]
as it came: {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, legacy: {x: [int32 1, null]}, code: string "low", w: string "7", price: decimal 2.5, old: decimal 3.5, grade: string "A", tags: [string "new"], label: string "low!", sealed: bool false}
changed in place: {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, legacy: {x: [int32 1, null, int32 2]}, code: string "low", w: string "7", price: decimal 2.5, old: decimal 3.5, grade: string "A", tags: [string "new"], label: string "low!", sealed: bool false}
a copy: [true, false, 7, 7, "LOW"] {"x" => [1, nil, 2]}
its order: ["_id", "w", "grade", "tags", "code", "price", "label", "sealed", "legacy", "old"]
by a path: [2, [1, nil, 2], nil, true]
assigned: {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, legacy: {x: [int32 1, null, int32 2]}, code: string "", w: int32 8, price: decimal 2.5, old: decimal 3.5, grade: string "A", tags: [string "new"], label: string "low!", sealed: bool false}
nil is no default's: {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, w: null, grade: null, tags: null, sealed: null, label: null}
filtered: {"a" => 1, "b" => nil} {"b" => nil, "c" => {"d" => 2}} 1 2 {"a" => 1, "b" => nil, "c" => {"d" => 2}}
without an id: [true, true, true]
by either key: [1, {"b" => 1}]
an id of another type: "sku-1" true
times: Time 2026-12-30T03:00:00.000000Z Time 2026-12-30T00:00:00.000000Z Date 2026-12-30
checked as stored: [7, true, []]
checked as stored: [nil, false, ["Weight is not a number"]]
there as stored: [true, true, true, true, true, true, false, false, false]
a writer of the model's: X {_id: int32 1, w: string "abc", sealed: string "f", price: string "x", code: string "X", label: string "", grade: null, tags: [string "new"]}
decimals of no field: {"x" => [BigDecimal 1.5, {"y" => BigDecimal 2.0}]} BigDecimal 1.5 {"x" => [BigDecimal 1.5, {"y" => BigDecimal 2.0}]} {_id: int32 1, legacy: {x: [decimal 1.5, {y: decimal 2.0}]}, w: {x: [decimal 1.5, {y: decimal 2.0}]}, grade: string "A", tags: [string "new"], label: string "!", sealed: bool false}
by a Symbol: BigDecimal 2.0 BigDecimal 2.0
days put in later: {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, w: int32 3, grade: string "A", tags: [int32 1, date 2026-01-02T00:00:00.000000Z, [date 2026-01-02T01:00:00.000000Z]], extra: {a: int32 1, d: {e: date 2026-01-03T00:00:00.000000Z}}, label: string "!", sealed: bool false}
fields apart from variables: ["a note", "Ada", true, ["disk"]] {_id: objectId 64b7f0c2a1d3e4f5a6b7c8d9, _save_halted: [string "disk"], owner: string "Ada"}
to_json: at: "2026-01-02T03:04:05.000Z", day: "2026-01-02", n: 1, name: "a", none: nil, ok: false, rate: 2.5, tags: ["x", nil]
to_json, only: {"name":"a"}
as_json, a list: [{"name":"a"}]
as_json: at: "2026-01-02T03:04:05.000Z", day: "2026-01-02", n: 1, name: "a", none: nil, ok: false, rate: 2.5, tags: ["x", nil]
as_json, only: at: "2026-01-02T03:04:05.000Z", name: "a", none: nil
as_json, methods: {"name" => "a", "n" => 1}
serializable_hash: at: Time 2026-01-02T03:04:05.000000Z, day: Date 2026-01-02, n: 1, name: "a", none: nil, ok: false, rate: 2.5, tags: ["x", nil]
serializable_hash, only: day: Date 2026-01-02, n: 1, ok: false
to_json: at: nil, day: nil, n: 5, name: "b", none: nil, ok: false, rate: nil, tags: nil
to_json, only: {"name":"b"}
as_json, a list: [{"name":"b"}]
as_json: at: nil, day: nil, n: 5, name: "b", none: nil, ok: false, rate: nil, tags: nil
as_json, only: at: nil, name: "b", none: nil
as_json, methods: {"name" => "b", "n" => 5}
serializable_hash: at: nil, day: nil, n: 5, name: "b", none: nil, ok: false, rate: nil, tags: nil
serializable_hash, only: day: nil, n: 5, ok: false
a list, only: [{"day":null,"name":"c"}]
a password: [true, false, true, true, false, ["_id", "email", "password_digest"]]
inspected: [false, true]
once loaded: [true, true, true, false, true]
a blank one: [true, true]
another: [true, false, ["_id", "email", "password_digest"]]
none: [nil, false, false, ["Password can't be blank"]] {_id: int32 1, email: string "a@b", password_digest: null}
never one: [false, ["Password can't be blank"], false]
by another name: [["_id", "pwd"], "x", true, false]
an accessor of the model's: [nil, "x", "y", nil, "m", "m", ["x", nil]] {_id: int32 1, memo: string "x", tags: [int32 1]}
an accessor by a field's second name: ["l", "m", "l", "l", true] {_id: int32 1, al: string "l"}
an accessor by its stored name: ["l", "m", "m", "m", true] {_id: int32 1, al: string "m"}
a password named by a String: [["_id", "pin_digest"], true, false]
as given: [[5, "7", nil, nil], [5, 6], [5]]
given by its stored name: [false, ["Weight is not a number"], nil, true, false, "abc", nil]
a copy of decimals: {_id: int32 1, name: string "1.5", n: int32 1, rate: double 1.5, ok: null}
a copy of decimals: {_id: int32 1, name: string "-0.0", n: int32 0, rate: double -0.0, ok: null}
a copy of decimals: {_id: int32 1, name: string "1000.0", n: int32 1000, rate: double 1000.0, ok: null}
changed: ["_id", "code", "grade", "label", "sealed", "tags", "w"]
days before 1582-10-15: {_id: int32 1, w: int32 3, grade: string "A", tags: [date 1582-10-15T00:00:00.000000Z, date 1582-10-14T00:00:00.000000Z, date 1500-01-10T00:00:00.000000Z, date 1500-01-10T02:03:04.000000Z], label: string "!", sealed: bool false}
no Integer: x raises FloatDomainError, raises FloatDomainError {_id: int32 1, w: double NaN, code: string "x", grade: string "A", tags: [string "new"], label: string "x!", sealed: bool false}
assigned over it: 4 {_id: int32 1, w: int32 4, code: string "x", grade: string "A", tags: [string "new"], label: string "x!", sealed: bool false}
no Integer: x raises FloatDomainError, raises FloatDomainError {_id: int32 1, w: double Infinity, code: string "x", grade: string "A", tags: [string "new"], label: string "x!", sealed: bool false}
assigned over it: 4 {_id: int32 1, w: int32 4, code: string "x", grade: string "A", tags: [string "new"], label: string "x!", sealed: bool false}
no UTF-8: raises EncodingError, raises EncodingError
its JSON: {"_id":1,"at":"2026-01-02T03:04:05.000Z","day":"2026-01-02","n":1,"name":"a","none":null,"ok":false,"rate":2.5,"tags":["x",null]}
its JSON, with what no field has: {"_id":1,"at":null,"day":null,"legacy":{"x":[1,null]},"n":null,"name":null,"none":null,"ok":false,"rate":null,"tags":null,"zed":null}
its Hash: ["_id", "at", "day", "n", "name", "none", "ok", "rate", "tags"]
nothing shared: {_id: int32 1, w: [[int32 1]], tags: [[int32 1]], extra: {a: [int32 1]}, legacy: {x: [int32 1]}, grade: string "A", label: string "!", sealed: bool false}
filtered, by a Symbol: [1, 2]
a Decimal128 on either runtime: BigDecimal 1.5 BigDecimal 1.5 {_id: decimal 1.50, old: decimal 1.50, w: int32 3, grade: string "A", tags: [string "new"], label: string "!", sealed: bool false}
a Decimal128 on either runtime: [BigDecimal 1.5, [BigDecimal 1.5]] BigDecimal 1.5 {_id: [decimal 1.5, [decimal 1.5]], old: decimal 1.50, w: int32 3, grade: string "A", tags: [string "new"], label: string "!", sealed: bool false}
a Decimal128 on either runtime: {"a" => {"b" => BigDecimal 1.5}} BigDecimal 1.5 {_id: {a: {b: decimal 1.5}}, old: decimal 1.50, w: int32 3, grade: string "A", tags: [string "new"], label: string "!", sealed: bool false}
in a list and a document: [BigDecimal 1.5, [BigDecimal 1.5]] {"a" => [BigDecimal 1.5]}
a BigDecimal on either runtime: BigDecimal 1.5 {_id: int32 1, price: decimal 1.5, w: int32 3, grade: string "A", tags: [string "new"], label: string "!", sealed: bool false}
"#;

#[test]
fn codecs_on_cruby() {
    // The gem's names for what the driver's own BSON module has.
    let gem = "def BSON.encode(document)\n  BSON::Document.new(document).to_bson.to_s\nend\n\
               def BSON.decode(bytes)\n  BSON::Document.from_bson(BSON::ByteBuffer.new(bytes))\nend\n";
    if let Some(printed) = on_cruby("codecs_on_cruby", app().write("app/services/as_json.rb", AS_JSON), &program(gem, false)) {
        compare(&printed, false);
    }
}

#[test]
fn codecs_on_spinel() {
    if let Some(printed) = on_spinel("codecs_on_spinel", app(), &program("", true)) {
        compare(&printed, true);
    }
}

/// The names of the generated methods are the compiler's, and a loaded document runs no constructor of the app's.
#[test]
fn an_app_cant_take_a_generated_name() {
    let service = |name: &str, body: &str| format!("class Barrel\n  include Mongoid::Document\n  {body}\nend\n# {name}\n");
    for (name, body) in [
        ("__to_bson_document", "def __to_bson_document\n    1\n  end"),
        ("__from_bson_document", "def self.__from_bson_document(doc)\n    doc\n  end"),
        ("__stored", "field :__stored, type: String"),
        ("__kept", "field :other, as: :__kept, type: String"),
        ("initialize", "def initialize(attrs = {})\n    super(attrs)\n  end"),
    ] {
        let errors = documents_app().write("app/models/barrel.rb", &service(name, body)).check_errors();
        assert!(errors.iter().any(|e| e.contains(&format!("`{name}`")) && e.contains("Barrel")), "{name}: {errors:?}");
    }
    let built = "module Built\n  def initialize(attrs = nil)\n    super\n  end\nend\n";
    let outer = "module Outer\n  include Built\nend\n";
    let app = documents_app().write("app/models/built.rb", built).write("app/models/outer.rb", outer);
    let errors = app.write("app/models/barrel.rb", &service("a module's", "include Outer")).check_errors();
    assert!(errors.iter().any(|e| e.contains("`initialize` of Built") && e.contains("Barrel")), "{errors:?}");
    let module = "module Encoded\n  def __written\n    []\n  end\nend\n";
    let errors = documents_app().write("app/models/encoded.rb", module).check_errors();
    assert!(errors.iter().any(|e| e.contains("`__written` of Encoded")), "{errors:?}");
}

/// A field's methods would take the place of the runtime's own by its name, and its variable must be no other's.
#[test]
fn a_field_cant_take_a_name_of_the_runtimes() {
    let app = || documents_app().write("app/models/bare.rb", "class Bare\n  include Mongoid::Document\nend\n");
    let mut names = std::collections::BTreeSet::new();
    for target in [BuildTarget::Ruby, BuildTarget::Spinel] {
        let (tree, _) = app().emit(target);
        let mut files = ruby_files(&tree.join("runtime"));
        files.extend(ruby_files(&tree.join("app/models/bare.rb")));
        for (path, text) in files {
            // JSON looks for a field's own by its name.
            let theirs = text.replace("instance_variable_defined?(\"@__field_#{n}\")", "");
            assert!(!theirs.contains("@__field_"), "{} has a variable a field may have", path.display());
            names.extend(document_methods(&text));
        }
    }
    // Enough of them that the search still works.
    for name in ["error_details", "saved_changes", "id_previously_changed", "to_param", "broadcast_append", "to_gid", "_json_columns"] {
        assert!(names.contains(name), "{name} is not in {names:?}");
    }
    let errors_of = |names: &[&str]| -> Vec<String> {
        let mut app = documents_app();
        for (i, name) in names.iter().enumerate() {
            let source = format!("class M{i}\n  include Mongoid::Document\n  field :{name}, type: Array\nend\n");
            app = app.write(&format!("app/models/m{i}.rb"), &source);
        }
        app.check_errors()
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let errors = errors_of(&names);
    let refused = |i: usize, name: &str| errors.iter().any(|e| e.contains(&format!("`{name}` of M{i}:")));
    let free: Vec<_> = names.iter().enumerate().filter(|(i, name)| !refused(*i, name)).collect();
    assert!(free.is_empty(), "not refused: {free:?}");
    // The text of a time, which its model has a reader for.
    let raw = "class Barrel\n  include Mongoid::Document\n  field :at, type: Time\n  field :at_raw, type: String\nend\n";
    let errors = documents_app().write("app/models/barrel.rb", raw).check_errors();
    assert!(errors.iter().any(|e| e.contains("`at_raw` of Barrel")), "{errors:?}");
    // Not every field is refused.
    let errors = errors_of(&["at_raw", "_type", "_save_halted", "lock_version"]);
    assert!(!errors.iter().any(|e| e.contains("method of its own")), "{errors:?}");
}

/// A document has no variable `@name` for a field, so what reads one finds nil, and says nothing. The compiler's own code
/// must not, for any of the macros a document takes, nor the runtime's, which makes such a name from a String.
#[test]
fn nothing_reads_a_field_by_a_plain_variable() {
    const PROBE: &str = r#"class Probe
  include Mongoid::Document
  include Mongoid::Timestamps
  include ActiveModel::SecurePassword
  field :zq_text, type: String, default: "a"
  field :zq_whole, type: Integer, default: -> { 1 }
  field :zq_rate, type: Float
  field :zq_exact, type: BigDecimal
  field :zq_flag, type: Mongoid::Boolean, default: false
  field :zq_day, type: Date
  field :zq_time, type: Time
  field :zq_stamp, type: DateTime
  field :zq_ref, type: BSON::ObjectId
  field :zq_list, type: Array
  field :zq_table, type: Hash
  field :zq_short, as: :zq_long, type: String
  field :zq_secret_digest, type: String
  has_secure_password :zq_secret
  validates :zq_text, presence: true, length: { minimum: 1, maximum: 9 }, format: { with: /a/ }
  validates :zq_whole, numericality: { greater_than: 0, only_integer: true }, comparison: { less_than: 9 }
  validates :zq_rate, :zq_exact, numericality: { less_than: 5 }, allow_nil: true
  validates :zq_flag, inclusion: { in: [true, false] }
  validates :zq_long, exclusion: { in: ["b"] }, confirmation: true
  validates :zq_list, absence: true, if: :zq_flag
  validates :zq_table, acceptance: true, unless: -> { zq_flag }
  broadcasts_to :zq_text
  broadcasts_to ->(probe) { probe.zq_long }
  validates_presence_of :zq_day, :zq_time, :zq_stamp, :zq_ref, on: :update
  before_validation :tidy
  delegate :length, to: :zq_text, prefix: true

  def tidy
    self.zq_text = zq_text.to_s.strip
    self.zq_whole += 1
    self.zq_list ||= []
  end
end
"#;
    const PROBES: &str = r#"class Probes
  def self.all(probe)
    probe.zq_whole += 1
    probe.assign_attributes(zq_text: "a", zq_secret: "b")
    [probe.to_json(only: [:zq_text]), probe.as_json, probe.serializable_hash, probe.changed, probe.changes, probe.zq_text_changed?,
     probe.zq_text_was, probe.dup, probe.attributes, probe.valid?, probe.authenticate_zq_secret("b"), probe.zq_text_length, probe.inspect]
  end
end
"#;
    let app = || documents_app().write("app/models/probe.rb", PROBE).write("app/services/probes.rb", PROBES);
    let fields = [
        "zq_text", "zq_whole", "zq_rate", "zq_exact", "zq_flag", "zq_day", "zq_time", "zq_stamp", "zq_ref", "zq_list", "zq_table", "zq_long", "zq_short",
        "zq_secret_digest", "cargo", "weight_tons", "hazardous",
    ];
    for target in [BuildTarget::Ruby, BuildTarget::Spinel] {
        let mut read = Vec::new();
        for (path, text) in ruby_files(&app().emit(target).0) {
            // A form's parameters are a class of their own.
            if path.ends_with("app/models/shipment_params.rb") {
                continue;
            }
            for line in text.lines() {
                let names = line.split('@').skip(1).map(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap());
                if names.into_iter().any(|name| fields.iter().any(|f| name == *f || name.strip_suffix("_raw") == Some(*f))) {
                    read.push(format!("{}: {}", path.display(), line.trim()));
                }
            }
        }
        assert!(read.is_empty(), "a document's field is in `@__field_<name>`, so these read or write another variable: use its accessor\n{read:#?}");
    }

    // Those whose code would are refused.
    for (declaration, why) in [
        ("encrypts :token", "`encrypts` of a Mongoid document"),
        ("has_json :token, open: true", "`has_json` of a Mongoid document"),
        ("has_secure_password :token", "`token` of Sealed: a field has that name"),
        ("has_secure_password\n  has_secure_password :pin", "`pin` of Sealed: a document has one"),
        ("field :password_confirmation, type: String\n  has_secure_password", "`password_confirmation` of Sealed: a field has that name"),
        ("has_secure_password\n  field :c, as: :password_challenge, type: String", "`password_challenge` of Sealed: a field has that name"),
        ("field :pin_salt, as: :s, type: String\n  has_secure_password :pin", "`pin_salt` of Sealed: a field has that name"),
        ("has_secure_password \"pin\", validations: false\n  field :pin_confirmation, type: String", "`pin_confirmation` of Sealed: a field has that name"),
    ] {
        let sealed = format!("class Sealed\n  include Mongoid::Document\n  field :token, type: String\n  field :password_digest, type: String\n  {declaration}\nend\n");
        let errors = documents_app().write("app/models/sealed.rb", &sealed).check_errors();
        assert!(errors.iter().any(|e| e.contains(why)), "{declaration}: {errors:?}");
    }

    // The runtime's files that make a variable's name of a value, `"@#{name}"` or with `_raw` or `_before_type_cast` after it, and how often. None of these asks for a
    // document's field, but for the JSON's, which asks for `@__field_` too. See to that for a new one, then count it here.
    let known = [
        ("action_view_helpers_cruby.rb", 2),
        ("action_view_tags.rb", 3),
        ("active_record_bang.rb", 4),
        ("active_record_migration_cruby.rb", 6),
        ("active_record_relation_ext.rb", 2),
        ("active_record_serialization.rb", 2),
        ("active_support_core_ext.rb", 1),
        ("cookie_round_trip_cruby.rb", 2),
        ("typed_store.rb", 1),
    ];
    let runtime = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
    let mut found = Vec::new();
    for (path, text) in ruby_files(&runtime) {
        let names = text.lines().filter(|l| !l.trim_start().starts_with('#')).flat_map(|l| l.split("\"@#{").skip(1));
        let ends = |end: &str| ["", "_raw", "_before_type_cast"].iter().any(|form| end.strip_prefix(form).is_some_and(|rest| rest.starts_with('"')));
        let count = names.filter(|rest| rest.split_once('}').is_some_and(|(name, end)| !name.contains('"') && ends(end))).count();
        if count > 0 {
            let path = path.strip_prefix(&runtime).unwrap().to_string_lossy().replace('\\', "/");
            found.push((path.trim_start_matches("spinel/scaffold/ruby_overlay/runtime/").to_string(), count));
        }
    }
    found.sort();
    let known = known.map(|(path, count)| (path.to_string(), count));
    assert!(
        found == known,
        "The runtime makes a variable's name of a value in more or fewer places than are listed. Look at each new one: if it can \
         meet a document, whose fields are in `@__field_<name>`, have it use the field's accessor. Then correct `known`.\n\
         found {found:?}\nknown {known:?}"
    );
}

fn ruby_files(root: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
    let (mut dirs, mut out) = (vec![root.to_path_buf()], Vec::new());
    while let Some(path) = dirs.pop() {
        if path.is_dir() {
            dirs.extend(std::fs::read_dir(&path).expect("read the directory").map(|e| e.unwrap().path()));
        } else if path.extension().is_some_and(|e| e == "rb") {
            let text = std::fs::read_to_string(&path).expect("read the file");
            out.push((path, text));
        }
    }
    out
}

/// The instance methods an emitted file gives a document, without a final `=`, `?` or `!`: those of the model, of
/// `ActiveRecord::Base` and of the modules the runtime mixes into it.
fn document_methods(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut scope: Vec<(usize, &str)> = Vec::new();
    for line in text.lines() {
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        let indent = line.len() - code.len();
        while scope.last().is_some_and(|(at, _)| indent <= *at) {
            scope.pop();
        }
        match code.split_whitespace().collect::<Vec<_>>()[..] {
            ["class" | "module", name, ..] if !line.ends_with("end") => scope.push((indent, name.trim_start_matches("::"))),
            ["def", name, ..] => {
                let owner = scope.iter().map(|(_, name)| *name).collect::<Vec<_>>().join("::");
                let name = name.split(['(', ';']).next().unwrap().trim_end_matches(['=', '?', '!']);
                let own = ["id", "_id"].contains(&name) || name.starts_with("update_from_");
                let word = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if OWNERS.contains(&owner.as_str()) && word && !own {
                    out.push(name.to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// What a document's methods come from; the last six are what `runtime/spinel/db_cruby.rb` prepends.
const OWNERS: [&str; 10] = [
    "Bare",
    "ActiveRecord::Base",
    "GlobalID::Identification",
    "Turbo::Broadcastable",
    "ActiveRecord::ResetTableDynamicReload",
    "ActiveRecord::AutoCachedAssocInvalidation",
    "ActiveRecord::DirtyCreateDefaultsBaseline",
    "ActiveRecord::DynamicSelectedAliases",
    "ActiveRecord::UpdateColumnsDynamicFallback",
    "ActiveRecord::SecondaryPoolInstanceMethods",
];

/// Every insert of the census that has a Shipment's fields alone is encoded.
#[test]
fn the_recordings_are_read_in_full() {
    let relations = ["embedded_create_with_parent", "nested_create_parent", "later_insert_without_defaults", "later_insert_what_was_loaded"];
    let shipments: Vec<&str> = census()
        .into_iter()
        .filter(|(step, doc)| !relations.contains(step) && elements(doc).iter().any(|e| e.key == "wb"))
        .map(|(step, _)| step)
        .collect();
    assert_eq!(shipments, INSERTS.map(|(step, _)| step));
    let sections = |recording: &'static str| recording.lines().filter_map(|l| l.strip_prefix("== ")).collect::<Vec<_>>();
    assert_eq!(sections(LOADS), TYPES.map(|(ty, _)| ty));
    assert_eq!(sections(BYTES), ["BigDecimal", "Array", "Hash"]);
}

fn app() -> emit_and_run::Overlay {
    documents_app().write("app/models/consignment.rb", CONSIGNMENT).write("app/models/barrel.rb", BARREL)
        .write("app/models/locker.rb", LOCKER)
        .write("app/models/slip.rb", SLIP)
        .write("app/models/account.rb", ACCOUNT)
        .write("app/models/member.rb", MEMBER)
        .write("app/models/ledger.rb", LEDGER)
        .write("app/models/tin.rb", TIN)
        .write("app/models/can.rb", CAN)
        .write("app/models/vault.rb", VAULT)
        .write("app/services/barrels.rb", BARRELS)
}

fn program(prelude: &str, spinel: bool) -> String {
    let mut out = format!("require_relative \"boot\"\n{prelude}{HELPERS}");
    out += "def hex(record)\n  BSON.encode(record.__to_bson_document).unpack1(\"H*\")\nend\n\
            def bin(text)\n  BSON.decode([text].pack(\"H*\"))\nend\n";
    out += "def kept_id(record)\n  record.id = HEX\n  hex(record)\nend\n";
    // As a save does, with a microsecond more than the document can hold.
    out += "def kept(record, id, ms)\n  record.id = id\n  at = Time.at(ms / 1000, ms % 1000 * 1000 + 999).utc\n  \
            record.updated_at = at\n  record.created_at = at\n  hex(record)\nend\n";
    let census = census();
    for (step, record) in INSERTS.iter().chain(&FIXTURE_INSERTS) {
        let doc = insert(&census, step);
        let (id, at) = (hex(field(doc, "_id").value), date(field(doc, "updated_at").value));
        out += &format!("puts kept(({record}), {id:?}, {at})\n");
    }
    for (_, doc) in &census {
        out += &format!("puts hex(Shipment.__from_bson_document(bin({:?})))\n", hex(doc));
    }
    for (step, _) in INSERTS {
        out += &format!("puts hex(Consignment.__from_bson_document(bin({:?})))\n", hex(insert(&census, step)));
    }
    let (bare, loaded) = (insert(&census, "later_insert_without_defaults"), insert(&census, "later_insert_what_was_loaded"));
    out += &format!("old = Consignment.__from_bson_document(bin({:?}))\nold.id = {:?}\nputs hex(old)\n", hex(bare), hex(field(loaded, "_id").value));

    for (ty, model) in TYPES {
        let name = model.to_lowercase();
        out += &format!(
            "def {name}(value)\n  text = hex({model}.new(v: value))\n  text + \" \" + shown({model}.__from_bson_document(bin(text)).v)\n\
             rescue StandardError => e\n  \"raises \" + e.class.to_s\nend\n\
             def load_{name}(value)\n  bytes = BSON.encode({{ \"_id\" => 1, \"v\" => value }})\n  \
             record = {model}.__from_bson_document(BSON.decode(bytes))\n  \
             shown(record.v) + \" | \" + (BSON.encode(record.__to_bson_document) == BSON.encode(BSON.decode(bytes))).to_s\n\
             rescue StandardError => e\n  \"raises \" + e.class.to_s\nend\n",
        );
        for cast in casts().iter().filter(|c| c.ty == ty && !(spinel && c.input == TOO_BIG)) {
            out += &format!("puts {name}({})\n", literal(cast.input));
        }
        out += &format!(
            "def bytes_{name}(value)\n  text = kept_id({model}.new(v: value))\n  loaded = {model}.__from_bson_document(bin(text))\n  \
             text + \" | \" + hex(loaded) + \" | \" + shown(loaded.v)\nend\n"
        );
        for (input, _) in section(BYTES, ty) {
            out += &format!("puts bytes_{name}({input})\n");
        }
        for (input, _) in section(LOADS, ty) {
            out += &format!("puts load_{name}({input})\n");
        }
    }
    out += &format!(
        "def saved(wagon)\n  wagon.updated_at = {NOW}\n  wagon.created_at = {NOW} unless wagon.attributes.key?(\"created_at\")\n  hex(wagon)\nend\n"
    );
    for (_, step) in STEPS {
        out += &format!("puts attempt {{ saved(({step})) }}\n");
    }
    for (tons, _) in integers().iter().filter(|(tons, _)| !(spinel && *tons == TOO_BIG)) {
        out += &format!("puts attempt {{ hex(Wagon.new(tons: {tons})) }}\n");
    }
    for line in LOADED.lines().filter(|l| !(spinel && l.contains("AsJson"))) {
        out += &format!("{line}\n");
    }
    out
}

/// The program's output, line by line.
fn compare(printed: &str, spinel: bool) {
    let mut lines = printed.lines();
    let mut wrong = Vec::new();
    let mut check = |what: String, expected: String, shape: &dyn Fn(&str) -> String| {
        let found = shape(lines.next().unwrap_or("(nothing)"));
        let expected = if spinel { expected } else { on_this_ruby(&what, expected) };
        if found != expected {
            wrong.push(format!("{what}\n  expected {expected}\n  found    {found}"));
        }
    };
    let as_printed = |line: &str| line.to_string();
    // The bytes, with what they say, since a difference in hex says little.
    let bytes = |text: &str| format!("{text} {}", unhex(text).map_or_else(String::new, |doc| document(&doc)));

    let census = census();
    for (step, _) in INSERTS {
        check(format!("insert {step}"), bytes(&hex(insert(&census, step))), &bytes);
    }
    for (step, _) in FIXTURE_INSERTS {
        let given = ["create_every_type", "create_from_form"].contains(&step);
        let doc = only(insert(&census, step), |key| {
            ["_id", "name", "cargo", "weight_tons", "rate", "updated_at", "created_at"].contains(&key) || (given && key == "hazardous")
        });
        check(format!("fixture insert {step}"), bytes(&hex(&doc)), &bytes);
    }
    for (step, doc) in &census {
        check(format!("fixture reload {step}"), bytes(&hex(doc)), &bytes);
    }
    for (step, _) in INSERTS {
        check(format!("reload {step}"), bytes(&hex(insert(&census, step))), &bytes);
    }
    check("later_insert_what_was_loaded".into(), bytes(&hex(insert(&census, "later_insert_what_was_loaded"))), &bytes);

    for (ty, _) in TYPES {
        for cast in casts().iter().filter(|c| c.ty == ty && !(spinel && c.input == TOO_BIG)) {
            let read_back = plain_time(cast.read_back);
            let mut expected = match cast.stored {
                Some(stored) => format!("{{_id: objectId <id>, v: {stored}}} {read_back}"),
                None => read_back,
            };
            // spinel-mongo writes a Symbol as a String.
            if spinel {
                expected = expected.replace("symbol :b", "string \"b\"").replace("symbol :d", "string \"d\"").replace(":b,", "\"b\",").replace("=> :d", "=> \"d\"");
            }
            check(format!("{ty} {}", cast.input), expected, &|line| match line.split_once(' ') {
                Some((text, read)) if text != "raises" => format!("{} {read}", unhex(text).map_or_else(|| text.to_string(), |doc| document(&doc))),
                _ => line.to_string(),
            });
        }
        for (input, recorded) in section(BYTES, ty) {
            let [stored, loaded, read] = recorded.splitn(3, " | ").collect::<Vec<_>>()[..] else { panic!("{recorded}") };
            // Read as a BigDecimal, a decimal is written with a digit after the point. The gem reads every one so, and
            // spinel-mongo only those this codec makes of a list's and a document's.
            let loaded = if spinel && ty == "BigDecimal" { stored } else { loaded };
            let all = |stored: &str, loaded: &str, read: &str| format!("{}\n           {}\n           {read}", bytes(stored), bytes(loaded));
            check(format!("bytes of {ty} {input}"), all(stored, loaded, read), &|line| match line.splitn(3, " | ").collect::<Vec<_>>()[..] {
                [stored, loaded, read] => all(stored, loaded, read),
                _ => line.to_string(),
            });
        }
        for (input, read) in section(LOADS, ty) {
            check(format!("{ty} loaded from {input}"), loaded(ty, input, read, spinel), &as_printed);
        }
    }
    let rendered = |line: &str| unhex(line).map_or_else(|| line.to_string(), |doc| document(&doc).replace(NOW_STORED, "<now>"));
    for (name, insert) in recorded_steps().iter().filter(|(name, _)| *name != "a block") {
        check(format!("step {name}"), insert.clone(), &rendered);
    }
    for (tons, stored) in integers().iter().filter(|(tons, _)| !(spinel && *tons == TOO_BIG)) {
        check(format!("tons {tons}"), stored.to_string(), &|line| {
            unhex(line).map_or_else(|| line.to_string(), |doc| field(&doc, "tons").to_string())
        });
    }
    for (i, line) in LOADED_PRINTS.lines().filter(|l| !(spinel && l.starts_with("as_json"))).enumerate() {
        check(format!("loaded, line {}", i + 1), line.to_string(), &|line| {
            let (text, last) = line.rsplit_once(' ').unwrap_or(("", line));
            unhex(last).map_or_else(|| line.to_string(), |doc| format!("{text} {}", document(&doc)))
        });
    }
    let rest: Vec<&str> = lines.collect();
    assert!(wrong.is_empty() && rest.is_empty(), "{} differ:\n{}\nmore: {rest:?}", wrong.len(), wrong.join("\n"));
}

/// The emitted reader's Time is a plain one, at the zone's offset, where Mongoid's is a TimeWithZone.
fn plain_time(text: &str) -> String {
    text.replace("ActiveSupport::TimeWithZone", "Time")
}

/// What loading `input` prints, for the `read` Mongoid's reader gives: that, and whether the driver gets back what it read.
fn loaded(ty: &str, input: &str, read: &str, spinel: bool) -> String {
    let refused = match ty {
        "Array" => !read.starts_with('[') && read != "nil",
        "Hash" => !read.starts_with('{') && read != "nil",
        _ => false,
    };
    if refused {
        return "raises TypeError".into();
    }
    if read.starts_with("raises") {
        return read.into();
    }
    // Spinel has no Integer past 64 bits.
    if spinel && ty == "Integer" && ["1.0e+20", "BSON::Decimal128.new(\"1E+40\")", "\"1234567890123456789012345678901234567890.5\""].contains(&input) {
        return "raises RangeError".into();
    }
    // A list or document is held with BigDecimals, which have no trailing zeros. The gem reads every Decimal128 as one.
    let trimmed = spinel && input.contains("1.50") && input.starts_with(['[', '{']);
    format!("{} | {}", plain_time(read), !trimmed)
}

/// A recording's lines for a type: the value, as Ruby, and what Mongoid made of it.
fn section(recording: &'static str, ty: &str) -> Vec<(&'static str, &'static str)> {
    let section = recording.split("\n== ").find(|s| s.lines().next() == Some(ty)).unwrap_or_default();
    section.lines().filter_map(|line| line.split_once(" -> ")).collect()
}

/// The integers of `writes.expected` with what each is stored as, or the error.
fn integers() -> Vec<(&'static str, &'static str)> {
    let section = WRITES.split("\n== ").find(|s| s.starts_with("int32 and int64")).expect("the section");
    let lines = section.lines().filter_map(|line| line.split_once(": "));
    lines.filter(|(tons, _)| tons.parse::<i128>().is_ok()).collect()
}

/// Each document the census inserts, by its step.
fn census() -> Vec<(&'static str, Vec<u8>)> {
    let mut out = Vec::new();
    for line in CENSUS.lines() {
        let [step, "insert", command] = line.split(' ').collect::<Vec<_>>()[..] else { continue };
        let command = unhex(command).expect("a command");
        out.push((step, elements(field(&command, "documents").value)[0].value.to_vec()));
    }
    out
}

fn insert<'a>(census: &'a [(&str, Vec<u8>)], step: &str) -> &'a [u8] {
    &census.iter().find(|(name, _)| *name == step).unwrap_or_else(|| panic!("no insert {step}")).1
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of a document in hex, or `None` for any other text.
fn unhex(text: &str) -> Option<Vec<u8>> {
    let byte = |i: usize| text.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok());
    let bytes: Option<Vec<u8>> = (0..text.len()).step_by(2).map(byte).collect();
    bytes.filter(|b| b.len() >= 5 && int32(b) as usize == b.len())
}

struct Element<'a> {
    ty: u8,
    key: &'a str,
    value: &'a [u8],
}

fn int32(bytes: &[u8]) -> i32 {
    i32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn date(bytes: &[u8]) -> i64 {
    i64::from_le_bytes(bytes.try_into().unwrap())
}

fn elements(doc: &[u8]) -> Vec<Element<'_>> {
    let (mut at, end) = (4, int32(doc) as usize - 1);
    let mut out = Vec::new();
    while at < end {
        let key_end = at + 1 + doc[at + 1..].iter().position(|b| *b == 0).expect("the key's end");
        let value = &doc[key_end + 1..];
        let length = match doc[at] {
            0x01 | 0x09 | 0x11 | 0x12 => 8,
            0x02 | 0x0e => 4 + int32(value) as usize,
            0x03 | 0x04 => int32(value) as usize,
            0x05 => 5 + int32(value) as usize,
            0x07 => 12,
            0x08 => 1,
            0x0a => 0,
            0x10 => 4,
            0x13 => 16,
            other => panic!("BSON type {other:#x}"),
        };
        let key = std::str::from_utf8(&doc[at + 1..key_end]).expect("a key");
        out.push(Element { ty: doc[at], key, value: &value[..length] });
        at = key_end + 1 + length;
    }
    out
}

fn field<'a>(doc: &'a [u8], key: &str) -> Element<'a> {
    elements(doc).into_iter().find(|e| e.key == key).unwrap_or_else(|| panic!("no {key} in {}", document(doc)))
}

/// `doc` with the fields `keep` answers for.
fn only(doc: &[u8], keep: impl Fn(&str) -> bool) -> Vec<u8> {
    let mut out = vec![0; 4];
    for e in elements(doc).iter().filter(|e| keep(e.key)) {
        out.push(e.ty);
        out.extend(e.key.bytes().chain([0]).chain(e.value.iter().copied()));
    }
    out.push(0);
    let length = (out.len() as i32).to_le_bytes();
    out[..4].copy_from_slice(&length);
    out
}

/// A document as the recordings write one.
fn document(doc: &[u8]) -> String {
    let fields: Vec<String> = elements(doc).iter().map(|e| format!("{}: {e}", e.key)).collect();
    format!("{{{}}}", fields.join(", "))
}

impl std::fmt::Display for Element<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let v = self.value;
        let text = |bytes: &[u8]| String::from_utf8(bytes[4..bytes.len() - 1].to_vec()).expect("UTF-8");
        match self.ty {
            0x01 => write!(f, "double {}", double(f64::from_le_bytes(v.try_into().unwrap()))),
            0x02 => write!(f, "string {:?}", text(v)),
            0x03 => f.write_str(&document(v)),
            0x04 => write!(f, "[{}]", elements(v).iter().map(|e| e.to_string()).collect::<Vec<_>>().join(", ")),
            0x07 if self.key == "_id" && hex(v) != "64b7f0c2a1d3e4f5a6b7c8d9" => f.write_str("objectId <id>"),
            0x07 => write!(f, "objectId {}", hex(v)),
            0x08 => write!(f, "bool {}", v[0] == 1),
            0x09 => write!(f, "date {}", iso8601(date(v))),
            0x0a => f.write_str("null"),
            0x0e => write!(f, "symbol :{}", text(v)),
            0x10 => write!(f, "int32 {}", int32(v)),
            0x12 => write!(f, "int64 {}", date(v)),
            0x13 => write!(f, "decimal {}", decimal(u128::from_le_bytes(v.try_into().unwrap()))),
            other => write!(f, "type {other:#x} {}", hex(v)),
        }
    }
}

/// As Ruby writes a Float.
fn double(value: f64) -> String {
    if value.is_nan() || value.is_infinite() {
        return if value.is_nan() { "NaN" } else if value > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if value.abs() < 1e15 {
        return format!("{value:?}");
    }
    let text = format!("{value:e}");
    let (digits, exponent) = text.split_once('e').unwrap();
    format!("{digits}{}e+{exponent}", if digits.contains('.') { "" } else { ".0" })
}

/// A Decimal128 as its specification writes one.
fn decimal(bits: u128) -> String {
    let sign = if bits >> 127 == 1 { "-" } else { "" };
    match bits >> 122 & 0x1f {
        0x1f => return "NaN".into(),
        0x1e => return format!("{sign}Infinity"),
        _ => {}
    }
    let (digits, exponent) = ((bits & ((1 << 113) - 1)).to_string(), (bits >> 113 & 0x3fff) as i32 - 6176);
    let scientific = exponent + digits.len() as i32 - 1;
    if exponent > 0 || scientific < -6 {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        return format!("{sign}{first}{point}{rest}E{scientific:+}");
    }
    if exponent == 0 {
        return format!("{sign}{digits}");
    }
    let places = -exponent as usize;
    let digits = format!("{digits:0>width$}", width = places + 1);
    let (whole, fraction) = digits.split_at(digits.len() - places);
    format!("{sign}{whole}.{fraction}")
}

fn iso8601(ms: i64) -> String {
    let (days, ms) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let day = doy - (153 * mp + 2) / 5 + 1;
    let (h, m, s) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}000Z", ms % 1000)
}

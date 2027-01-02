# What Mongoid 9.1.1 sends and answers when a document is given the attributes of its
# others, as a nested form sends them (`accepts_nested_attributes_for`).
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/nested_attributes.rb > tests/mongoid_oracle/nested_attributes.expected
#
# tests/mongoid_nested_attributes_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_nested_attributes_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints every command as it is sent: a count by its filter, and a field that is read by its name.
class Sent
  def started(event)
    c = event.command
    case event.command_name
    when "find"
      more = ""
      more += " sort " + shown(c["sort"]) if c.key?("sort")
      more += " limit " + c["limit"].to_s if c.key?("limit")
      more += " fields " + c["projection"].keys.join(" ") if c.key?("projection")
      puts "  sends find " + c["find"] + " " + shown(c["filter"] || {}) + more
    when "insert" then c["documents"].each { |one| puts "  sends insert " + c["insert"] + " " + shown(one) }
    when "update" then c["updates"].each { |one| puts "  sends update " + (one["multi"] ? "all " : "") + c["update"] + " " + shown(one["q"]) + " " + shown(one["u"]) }
    when "delete" then c["deletes"].each { |one| puts "  sends delete " + (one["limit"] == 0 ? "all " : "") + c["delete"] + " " + shown(one["q"]) }
    when "aggregate" then puts "  sends count " + c["aggregate"] + " " + shown(c["pipeline"][0]["$match"])
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

# What the program does without Mongoid: it reads what is stored. The app's test has its own.
module Raw
  CLIENT = Mongo::Client.new(ENV.fetch("MONGODB_URI"), database: OWN)

  def self.stored(name, title) = CLIENT[name].find(name: title).first
end

puts "Recorded by nested_attributes.rb. Don't edit."

# == app/models/parcel.rb
class Parcel
  include Mongoid::Document
  field :name, type: String
  field :note, type: String
  embeds_many :inspections
  embeds_many :stamps
  embeds_one :label
  embeds_one :seal
  accepts_nested_attributes_for :inspections, :label, allow_destroy: true
  accepts_nested_attributes_for :stamps, reject_if: :all_blank, limit: 2
  accepts_nested_attributes_for :seal, update_only: true
  validates :name, presence: true
end

# == app/models/inspection.rb
class Inspection
  include Mongoid::Document
  field :inspector, type: String
  field :score, type: Integer
  embedded_in :parcel
  embeds_many :remarks
  accepts_nested_attributes_for :remarks, allow_destroy: true
  validates :inspector, presence: true
end

# == app/models/remark.rb
class Remark
  include Mongoid::Document
  field :text, type: String
  embedded_in :inspection
end

# == app/models/stamp.rb
class Stamp
  include Mongoid::Document
  field :code, type: String
  field :cents, type: Integer
  embedded_in :parcel
end

# == app/models/label.rb
class Label
  include Mongoid::Document
  field :code, type: String
  field :size, type: Integer
  embedded_in :parcel
end

# == app/models/seal.rb
class Seal
  include Mongoid::Document
  field :wax, type: String
  embedded_in :parcel
end

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  embeds_many :slats, cascade_callbacks: true
  embeds_many :nails
  accepts_nested_attributes_for :slats, allow_destroy: true, reject_if: lambda { |attributes| attributes["wood"] == "none" }
  accepts_nested_attributes_for :nails, allow_destroy: true, reject_if: :bent?
  before_save { puts "  crate before_save" }
  after_save { puts "  crate after_save" }

  def bent?(attributes)
    attributes["gauge"].to_s == "0"
  end
end

# == app/models/slat.rb
class Slat
  include Mongoid::Document
  include Mongoid::Timestamps
  field :wood, type: String
  embedded_in :crate
  before_save { puts "  slat before_save " + wood.to_s }
  after_save { puts "  slat after_save " + wood.to_s }
  before_create { puts "  slat before_create " + wood.to_s }
  before_update { puts "  slat before_update " + wood.to_s }
  after_update { puts "  slat after_update " + wood.to_s }
  before_destroy { puts "  slat before_destroy " + wood.to_s }
  after_destroy { puts "  slat after_destroy " + wood.to_s }
end

# == app/models/nail.rb
class Nail
  include Mongoid::Document
  field :gauge, type: Integer
  embedded_in :crate
  before_destroy { puts "  nail before_destroy " + gauge.to_s }
end

# == app/models/nested_writes.rb
class NestedWrites
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.names(parcel)
    parcel.inspections.map { |one| one.inspector.to_s }.join(",")
  end

  def self.made(name)
    parcel = Parcel.new(name: name)
    parcel.inspections.build(inspector: "ann")
    parcel.inspections.build(inspector: "bob")
    parcel.label = Label.new(code: "c")
    parcel.save
    Parcel.find_by(name: name)
  end

  def self.given(title, parcel, attributes)
    told(title, parcel.update(attributes).to_s + " " + names(parcel) + " " + parcel.errors.full_messages.join("; "))
  rescue StandardError => e
    told(title, e.class.name.to_s + " " + e.message.to_s.gsub(/\h{24}/, "an id").split("\n").map { |line| line.strip }.join(" ").strip)
  end

  def self.new_one
    parcel = Parcel.new("name" => "new", "inspections_attributes" => { "0" => { "inspector" => "ann", "score" => "3" }, "1" => { "inspector" => "bob", "_destroy" => "0" }, "2" => { "inspector" => "cat", "_destroy" => "1" } }, "label_attributes" => { "code" => "x", "size" => "4" })
    told("before", names(parcel) + " " + parcel.label.code.to_s + " " + parcel.new_record?.to_s)
    told("saved", parcel.save.to_s)
    other = Parcel.new(name: "from a list", inspections_attributes: [{ inspector: "dot" }, { inspector: "eve", score: 1 }])
    told("a list", other.save.to_s + " " + names(other))
  end

  def self.changed
    parcel = made("changed")
    ann = parcel.inspections.first.id.to_s
    bob = parcel.inspections.last.id.to_s
    given("one", parcel, "inspections_attributes" => { "0" => { "id" => ann, "score" => "5" } })
    given("both", parcel, "note" => "n", "inspections_attributes" => { "0" => { "id" => ann, "inspector" => "amy" }, "1" => { "id" => bob, "inspector" => "ben" } })
    given("the same", parcel, "inspections_attributes" => { "0" => { "id" => ann, "inspector" => "amy" } })
    given("by _id", parcel, "inspections_attributes" => { "0" => { "_id" => bob, "score" => "2" } })
  end

  def self.added
    parcel = made("added")
    given("one", parcel, "inspections_attributes" => { "0" => { "inspector" => "cat" } })
    given("two", parcel, "note" => "n", "inspections_attributes" => { "0" => { "inspector" => "dot" }, "1" => { "inspector" => "eve" } })
    given("by a form's times", parcel, "inspections_attributes" => { "1700000000002" => { "inspector" => "gus" }, "1700000000001" => { "inspector" => "fay" } })
  end

  def self.removed
    parcel = made("removed")
    ann = parcel.inspections.first.id.to_s
    bob = parcel.inspections.last.id.to_s
    given("one", parcel, "inspections_attributes" => { "0" => { "id" => ann, "_destroy" => "1" } })
    given("the last", parcel, "inspections_attributes" => { "0" => { "id" => bob, "_destroy" => "true" } })
    parcel = made("removed too")
    given("with a field", parcel, "note" => "n", "inspections_attributes" => { "0" => { "id" => parcel.inspections.first.id.to_s, "_destroy" => "1" } })
    parcel = made("kept")
    given("unchecked", parcel, "inspections_attributes" => { "0" => { "id" => parcel.inspections.first.id.to_s, "_destroy" => "0", "score" => "1" } })
  end

  def self.mixed
    parcel = made("mixed")
    ann = parcel.inspections.first.id.to_s
    bob = parcel.inspections.last.id.to_s
    given("all three", parcel, "note" => "n", "inspections_attributes" => { "0" => { "id" => ann, "inspector" => "amy" }, "1" => { "id" => bob, "_destroy" => "1" }, "2" => { "inspector" => "cat" } })
    parcel = made("mixed too")
    ann = parcel.inspections.first.id.to_s
    bob = parcel.inspections.last.id.to_s
    given("the first goes", parcel, "inspections_attributes" => { "0" => { "id" => ann, "_destroy" => "1" }, "1" => { "id" => bob, "inspector" => "ben" } })
  end

  def self.not_valid
    parcel = made("not valid")
    ann = parcel.inspections.first.id.to_s
    bob = parcel.inspections.last.id.to_s
    given("a change", parcel, "inspections_attributes" => { "0" => { "id" => ann, "inspector" => "" } })
    given("mended", parcel, "inspections_attributes" => { "0" => { "id" => ann, "inspector" => "amy" } })
    given("a new one", parcel, "inspections_attributes" => { "0" => { "inspector" => "" } })
    told("holds", parcel.inspections.size.to_s)
    parcel = Parcel.find_by(name: "not valid")
    given("one removed, and the parent not valid", parcel, "name" => "", "inspections_attributes" => { "0" => { "id" => bob, "_destroy" => "1" } })
    told("holds", parcel.inspections.size.to_s)
    parcel.name = "not valid"
    told("then", parcel.save.to_s + " " + names(parcel))
  end

  def self.not_found
    parcel = made("not found")
    given("another's", parcel, "inspections_attributes" => { "0" => { "id" => "5f000000000000000000abcd", "score" => "1" } })
    given("no id", parcel, "inspections_attributes" => { "0" => { "id" => "nope", "score" => "1" } })
    given("blank id", parcel, "inspections_attributes" => { "0" => { "id" => "", "inspector" => "cat" } })
  end

  def self.single
    parcel = made("single")
    code = parcel.label.id.to_s
    given("changed", parcel, "label_attributes" => { "id" => code, "code" => "d" })
    given("without an id", parcel, "label_attributes" => { "code" => "e" })
    given("removed", parcel, "label_attributes" => { "id" => code, "_destroy" => "1" })
    given("new", parcel, "label_attributes" => { "code" => "f" })
    given("seal", parcel, "seal_attributes" => { "wax" => "red" })
    given("seal again", parcel, "seal_attributes" => { "wax" => "blue" })
    given("with a field", parcel, "note" => "n", "label_attributes" => { "code" => "g" })
    given("seal by another's id", parcel, "seal_attributes" => { "id" => "5f000000000000000000abcd", "wax" => "green" })
    given("blank id", parcel, "label_attributes" => { "id" => "", "code" => "i" })
    given("another's id", parcel, "label_attributes" => { "id" => "5f000000000000000000abcd", "code" => "h" })
  end

  def self.rejected
    parcel = made("rejected")
    given("blank", parcel, "stamps_attributes" => { "0" => { "code" => "", "cents" => "" }, "1" => { "code" => "a", "cents" => "" } })
    told("stamps", parcel.stamps.size.to_s)
    given("too many", parcel, "stamps_attributes" => { "0" => { "code" => "b" }, "1" => { "code" => "c" }, "2" => { "code" => "d" } })
    told("stamps", parcel.stamps.size.to_s)
  end

  def self.further_in
    parcel = made("further")
    ann = parcel.inspections.first.id.to_s
    given("added", parcel, "inspections_attributes" => { "0" => { "id" => ann, "remarks_attributes" => { "0" => { "text" => "fine" }, "1" => { "text" => "late" } } } })
    parcel = Parcel.find_by(name: "further")
    fine = parcel.inspections.first.remarks.first.id.to_s
    late = parcel.inspections.first.remarks.last.id.to_s
    given("changed", parcel, "inspections_attributes" => { "0" => { "id" => ann, "remarks_attributes" => { "0" => { "id" => fine, "text" => "good" } } } })
    given("removed", parcel, "inspections_attributes" => { "0" => { "id" => ann, "remarks_attributes" => { "0" => { "id" => late, "_destroy" => "1" } } } })
  end

  def self.before_saving
    parcel = made("before saving")
    bob = parcel.inspections.last.id.to_s
    parcel.inspections_attributes = { "0" => { "id" => bob, "_destroy" => "1" }, "1" => { "inspector" => "cat" } }
    told("holds", names(parcel) + " " + parcel.changed?.to_s)
    parcel = Parcel.find_by(name: "before saving")
    parcel.inspections_attributes = { "0" => { "id" => bob, "inspector" => "", "_destroy" => "1" } }
    told("one that is not valid", parcel.save.to_s + " " + names(parcel))
    parcel.inspections_attributes = [{ "inspector" => "dot" }]
    told("added", parcel.save.to_s + " " + names(parcel) + " " + parcel.inspections.last.persisted?.to_s)
    parcel = Parcel.new(name: "never saved")
    parcel.inspections.build(inspector: "ann")
    parcel.inspections_attributes = [{ "id" => parcel.inspections.first.id.to_s, "_destroy" => "1" }, { "inspector" => "bob" }]
    told("a new one holds", names(parcel))
  end

  def self.crated(title, crate, attributes)
    told(title, crate.update(attributes).to_s + " " + crate.slats.map { |slat| slat.wood.to_s }.join(",") + " " + crate.nails.size.to_s)
  end

  def self.callbacks
    crate = Crate.new(name: "crate")
    crate.slats.build(wood: "oak")
    crate.slats.build(wood: "elm")
    crate.nails.build(gauge: 4)
    crate.save
    oak = crate.slats.first.id.to_s
    elm = crate.slats.last.id.to_s
    four = crate.nails.first.id.to_s
    crated("removed and changed", crate, "slats_attributes" => { "0" => { "id" => oak, "_destroy" => "1" }, "1" => { "id" => elm, "wood" => "ash" } })
    crated("added", crate, "slats_attributes" => { "0" => { "wood" => "fir" }, "1" => { "wood" => "none" } }, "nails_attributes" => { "0" => { "gauge" => "0" }, "1" => { "gauge" => "6" } })
    crated("removed", crate, "slats_attributes" => { "0" => { "id" => elm, "_destroy" => "1" } })
    crated("without callbacks", crate, "nails_attributes" => { "0" => { "id" => four, "_destroy" => "1" } })
  end
end

# == program
# An id is named by when it is first seen in a part.
SEEN = []

def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId
    SEEN.push(value.to_s) unless SEEN.include?(value.to_s)
    "id" + (SEEN.index(value.to_s).to_i + 1).to_s
  when Time then "a time"
  else value.inspect
  end
end

def stored(name, title)
  doc = Raw.stored(name, title)
  puts "  stored " + (doc.nil? ? "none" : shown(doc))
end

puts "", "== a new one"
SEEN.clear
NestedWrites.new_one
stored("parcels", "new")
stored("parcels", "from a list")
puts "", "== changed"
SEEN.clear
NestedWrites.changed
stored("parcels", "changed")
puts "", "== added"
SEEN.clear
NestedWrites.added
stored("parcels", "added")
puts "", "== removed"
SEEN.clear
NestedWrites.removed
stored("parcels", "removed")
stored("parcels", "removed too")
stored("parcels", "kept")
puts "", "== mixed"
SEEN.clear
NestedWrites.mixed
stored("parcels", "mixed")
stored("parcels", "mixed too")
puts "", "== not valid"
SEEN.clear
NestedWrites.not_valid
stored("parcels", "not valid")
puts "", "== not found"
SEEN.clear
NestedWrites.not_found
stored("parcels", "not found")
puts "", "== a single one"
SEEN.clear
NestedWrites.single
stored("parcels", "single")
puts "", "== rejected"
SEEN.clear
NestedWrites.rejected
stored("parcels", "rejected")
puts "", "== further in"
SEEN.clear
NestedWrites.further_in
stored("parcels", "further")
puts "", "== before it is saved"
SEEN.clear
NestedWrites.before_saving
stored("parcels", "before saving")
puts "", "== callbacks"
SEEN.clear
NestedWrites.callbacks
stored("crates", "crate")

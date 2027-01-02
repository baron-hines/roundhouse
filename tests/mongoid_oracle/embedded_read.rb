# How Mongoid 9.1.1 reads documents with others embedded in them, and the BSON it has
# for them after.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/embedded_read.rb > tests/mongoid_oracle/embedded_read.expected
#
# tests/mongoid_embedded_read_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_embedded_read_#{Process.pid}"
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

# What the program does without Mongoid: it stores a document, reads one, and has a record's BSON. The app's test has its own.
module Raw
  CLIENT = Mongo::Client.new(ENV.fetch("MONGODB_URI"), database: OWN)

  def self.put(name, doc) = CLIENT[name].insert_one(doc)
  def self.stored(name, id) = CLIENT[name].find(_id: id).first
  def self.document(record) = record.as_document
  def self.bytes(doc) = doc.to_bson.to_s
end

puts "Recorded by embedded_read.rb. Don't edit."

# == app/models/parcel.rb
class Parcel
  include Mongoid::Document
  field :name, type: String
  embeds_many :inspections
  embeds_one :label
  embeds_many :halts, class_name: "Stop", store_as: "st"
  field :note, type: String, default: "none"
end

# == app/models/inspection.rb
class Inspection
  include Mongoid::Document
  field :inspector, type: String
  field :passed, type: Mongoid::Boolean, default: false
  field :score, type: Integer
  field :seen_at, type: Time
  embedded_in :parcel
  embeds_many :remarks

  def summary
    inspector.to_s + (passed ? " passed " : " failed ") + parcel.name.to_s
  end
end

# == app/models/remark.rb
class Remark
  include Mongoid::Document
  field :text, type: String
  embedded_in :inspection
end

# == app/models/label.rb
class Label
  include Mongoid::Document
  field :code, type: String
  field :cost, type: BigDecimal
  embedded_in :parcel
end

# == app/models/stop.rb
class Stop
  include Mongoid::Document
  field :pl, as: :place, type: String
  field :kind, type: String, default: -> { "yard" }
  embedded_in :parcel
end

# == app/models/embedded_steps.rb
class EmbeddedSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.named(name)
    Parcel.find_by(name: name)
  end

  def self.names(parcel)
    parcel.inspections.map { |one| one.inspector.to_s }.join(",")
  end

  def self.lists
    parcel = named("full")
    told("map", names(parcel))
    told("size", parcel.inspections.size.to_s + " " + parcel.inspections.length.to_s + " " + parcel.inspections.count.to_s)
    told("empty?", parcel.inspections.empty?.to_s + " " + parcel.inspections.any?.to_s + " " + parcel.inspections.exists?.to_s)
    told("first", parcel.inspections.first.inspector.to_s + " " + parcel.inspections.last.inspector.to_s)
    told("at", parcel.inspections[1].inspector.to_s + " " + parcel.inspections[9].nil?.to_s)
    parcel.inspections.each { |one| told("each", one.inspector.to_s + " " + one.passed.to_s + " " + one.score.inspect) }
    parcel.inspections.each_with_index { |one, i| told("with index", i.to_s + " " + one.summary) }
    told("select", parcel.inspections.select { |one| one.passed }.map { |one| one.inspector.to_s }.join(","))
    told("to_a", parcel.inspections.to_a.length.to_s)
    told("include?", parcel.inspections.include?(parcel.inspections.first).to_s)
    told("same", parcel.inspections.first.equal?(parcel.inspections.first).to_s)
    told("seen", parcel.inspections.first.seen_at.utc.iso8601(3))
  end

  def self.found(title, parcel, id)
    told(title, parcel.inspections.find(id).inspector.to_s)
  rescue Mongoid::Errors::DocumentNotFound => e
    told(title, "none")
  end

  def self.finds(first, other)
    parcel = named("full")
    found("by id", parcel, first)
    found("by text", parcel, first.to_s)
    found("another's", parcel, other)
    found("no id", parcel, "x")
  end

  def self.one
    parcel = named("full")
    label = parcel.label
    told("label", label.nil? ? "none" : label.code.to_s + " " + label.cost.to_s)
    told("its parcel", label.nil? ? "none" : label.parcel.name.to_s + " " + (label.parcel == parcel).to_s)
    told("same", parcel.label.equal?(label).to_s)
    told("without", named("bare").label.nil?.to_s)
  end

  def self.backs
    parcel = named("full")
    told("owners", parcel.inspections.map { |one| (one.parcel == parcel).to_s }.join(" "))
    parcel.note = "changed"
    told("the same one", parcel.inspections.last.parcel.note.to_s + " " + parcel.label.parcel.note.to_s)
    first = parcel.inspections.first
    told("nested", first.remarks.map { |one| one.text.to_s }.join(",") + " " + (first.remarks.first.inspection == first).to_s + " " + first.remarks.first.inspection.parcel.note.to_s)
    told("without", parcel.inspections.last.remarks.size.to_s)
    alone = Inspection.new(inspector: "alone")
    told("alone", alone.parcel.nil?.to_s + " " + alone.new_record?.to_s)
  end

  def self.states
    parcel = named("full")
    told("parcel", parcel.changed?.to_s + " " + parcel.new_record?.to_s)
    told("inspections", parcel.inspections.map { |one| one.changed?.to_s + " " + one.new_record?.to_s + " " + one.persisted?.to_s }.join(","))
    told("label", parcel.label.changed?.to_s + " " + parcel.label.persisted?.to_s)
    told("save", parcel.save.to_s)
    told("valid?", parcel.valid?.to_s)
  end

  def self.renamed
    parcel = named("full")
    told("halts", parcel.halts.map { |one| one.place.to_s + " " + one.kind.to_s }.join(","))
    told("changed", parcel.halts.map { |one| one.changed?.to_s }.join(","))
  end

  def self.without(name)
    parcel = named(name)
    told("inspections", parcel.inspections.size.to_s + " " + parcel.inspections.empty?.to_s + " " + parcel.inspections.first.nil?.to_s + " " + names(parcel))
    told("note", parcel.note.to_s)
  end

  def self.json
    parcel = named("full")
    told("keys", parcel.as_json.keys.join(" "))
    told("an inspection", parcel.inspections.last.as_json.keys.join(" "))
    told("attributes", parcel.attributes.keys.join(" "))
    told("its text", parcel.to_json)
    told("an inspection's", parcel.inspections.first.to_json)
    told("without them", named("bare").to_json)
    told("an empty list", named("empty").to_json)
  end

  def self.again
    parcel = named("full")
    had = parcel.inspections.first
    parcel.reload
    told("reload", names(parcel) + " " + parcel.inspections.first.equal?(had).to_s + " " + parcel.label.code.to_s)
  end

  def self.several
    told("all", Parcel.order_by(name: :asc).map { |one| one.name.to_s + "=" + names(one) }.join(" "))
  end

  def self.parcel(name)
    named(name)
  end
end

# == program
def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId then NAMES.fetch(value.to_s, "an id")
  when Time then value.utc.iso8601(3)
  when BSON::Decimal128 then "decimal " + BigDecimal(value.to_s).to_s("F")
  when BigDecimal then "decimal " + value.to_s("F")
  else value.inspect
  end
end

NAMES = {}

def id(name)
  made = BSON::ObjectId.from_string("64b7f0c2a1d3e4f5a6b7c8" + (NAMES.length + 16).to_s(16))
  NAMES[made.to_s] = name
  made
end

def encoded(name, id)
  record = EmbeddedSteps.parcel(name)
  had = Raw.stored("parcels", id)
  has = Raw.document(record)
  puts "  stored " + shown(had)
  puts "  has " + shown(has)
  puts "  the same bytes: " + (Raw.bytes(had) == Raw.bytes(has)).to_s
end

AT = Time.utc(2026, 12, 30, 1, 2, 3, 456000)
FIRST = id("I-1")
OTHER = id("I-other")
FULL = id("P-full")
Raw.put("parcels", {
  "_id" => FULL, "name" => "full",
  "inspections" => [
    { "_id" => FIRST, "inspector" => "ann", "passed" => true, "score" => 7, "seen_at" => AT, "remarks" => [{ "_id" => id("R-1"), "text" => "ok" }, { "_id" => id("R-2"), "text" => "fine" }] },
    { "_id" => id("I-2"), "inspector" => "bob", "passed" => false, "score" => nil },
    { "_id" => id("I-3"), "passed" => true, "inspector" => "cy" }
  ],
  "note" => "n", "label" => { "_id" => id("L-1"), "code" => "c1", "cost" => BSON::Decimal128.new("1.50") },
  "st" => [{ "_id" => id("S-1"), "pl" => "dock", "kind" => "port" }]
})
BARE = id("P-bare")
Raw.put("parcels", { "_id" => BARE, "name" => "bare", "note" => "b" })
EMPTY = id("P-empty")
Raw.put("parcels", { "_id" => EMPTY, "name" => "empty", "inspections" => [], "label" => nil, "note" => "e" })
NONE = id("P-none")
Raw.put("parcels", { "_id" => NONE, "name" => "none", "inspections" => nil, "note" => "e" })
LACKING = id("P-lacking")
Raw.put("parcels", { "_id" => LACKING, "name" => "lacking", "inspections" => [{ "_id" => id("I-l"), "inspector" => "dee" }], "st" => [{ "_id" => id("S-l") }] })
ODD = id("P-odd")
Raw.put("parcels", { "_id" => ODD, "name" => "odd", "note" => "o", "inspections" => [{ "_id" => id("I-o"), "inspector" => 5, "passed" => "yes", "extra" => { "a" => [1] }, "score" => "12" }], "more" => 1 })

puts "", "== a list"
EmbeddedSteps.lists
puts "", "== finding one"
EmbeddedSteps.finds(FIRST, OTHER)
puts "", "== a single one"
EmbeddedSteps.one
puts "", "== their owners"
EmbeddedSteps.backs
puts "", "== as read"
EmbeddedSteps.states
puts "", "== stored by another name"
EmbeddedSteps.renamed
puts "", "== an empty list"
EmbeddedSteps.without("empty")
puts "", "== no list"
EmbeddedSteps.without("bare")
puts "", "== a null list"
EmbeddedSteps.without("none")
puts "", "== JSON and attributes"
EmbeddedSteps.json
puts "", "== reloaded"
EmbeddedSteps.again
puts "", "== several"
EmbeddedSteps.several
puts "", "== the bytes"
encoded("full", FULL)
puts "", "== the bytes without them"
encoded("bare", BARE)
puts "", "== the bytes of an empty list"
encoded("empty", EMPTY)
puts "", "== the bytes of a null list"
encoded("none", NONE)
puts "", "== the bytes of what is missing"
encoded("lacking", LACKING)
puts "", "== the bytes of what has no field"
encoded("odd", ODD)

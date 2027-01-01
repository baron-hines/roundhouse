# What Mongoid 9.1.1 answers and sends for each `uniqueness:` that Roundhouse
# runs. Needs the mongoid gem and a MongoDB server, on which it makes a
# database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/uniqueness.rb > tests/mongoid_oracle/uniqueness.expected
#
# tests/mongoid_queries_mongo_runtime.rs gives an app the files below and runs
# the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_uniqueness_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints each query as it is sent.
class Sent
  def started(event)
    puts "  asked " + shown(event.command["filter"]) if event.command_name == "find"
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

def insert(name, document)
  Mongoid.default_client[name].insert_one(document)
end

puts "Recorded by uniqueness.rb. Don't edit."

# == app/models/berth.rb
class Berth
  include Mongoid::Document
  field :code, type: String
  validates :code, uniqueness: true
end

# == app/models/scoped_berth.rb
class ScopedBerth
  include Mongoid::Document
  field :code, type: String
  field :yard, type: String
  field :tr, as: :track, type: Integer
  validates :code, uniqueness: { scope: [:yard, :track], message: "is in use" }
end

# == app/models/nil_berth.rb
class NilBerth
  include Mongoid::Document
  field :code, type: String
  validates :code, uniqueness: { allow_nil: true }
end

# == app/models/blank_berth.rb
class BlankBerth
  include Mongoid::Document
  field :code, type: String
  validates_uniqueness_of :code, allow_blank: true
end

# == app/models/typed_berth.rb
class TypedBerth
  include Mongoid::Document
  field :tr, as: :track, type: Integer
  field :price, type: BigDecimal
  field :due, type: Time
  field :day, type: Date
  field :open, type: Mongoid::Boolean
  field :tags, type: Array
  validates :track, uniqueness: true
  validates :price, uniqueness: true, allow_nil: true
  validates :due, uniqueness: true, allow_nil: true
  validates :day, uniqueness: true, allow_nil: true
  validates :open, uniqueness: true, allow_blank: true
  validates :tags, uniqueness: true, allow_blank: true
end

# == app/services/uniqueness_checks.rb
class UniquenessChecks
  def self.say(what, valid, messages)
    puts what + ": " + valid.inspect + " " + messages.inspect
  end

  def self.berth(what, berth)
    valid = berth.valid?
    say(what, valid, berth.errors.full_messages)
  end

  def self.scoped(what, berth)
    valid = berth.valid?
    say(what, valid, berth.errors.full_messages)
  end

  def self.nils(what, berth)
    valid = berth.valid?
    say(what, valid, berth.errors.full_messages)
  end

  def self.blanks(what, berth)
    valid = berth.valid?
    say(what, valid, berth.errors.full_messages)
  end

  def self.typed(what, berth)
    valid = berth.valid?
    say(what, valid, berth.errors.full_messages)
  end

  def self.new_ones
    berth("taken", Berth.new(code: "AB"))
    berth("another case", Berth.new(code: "ab"))
    berth("nil", Berth.new(code: nil))
    berth("empty", Berth.new(code: ""))
    berth("a dot", Berth.new(code: "aXc"))
    berth("a Symbol", Berth.new(code: :AB))
    berth("nothing given", Berth.new)
    saved = Berth.new(code: "AB")
    puts "save: " + saved.save.inspect
  end

  def self.stored_ones(id)
    berth("unchanged", Berth.find(id))
    berth = Berth.find(id)
    berth.code = "a.c"
    berth("taken", berth)
    berth.code = "AB"
    berth("changed back", berth)
    berth.code = "ab"
    berth("free", berth)
    puts "save: " + berth.save.inspect
    berth("saved", berth)
    berth.code = "AB"
    puts "save: " + berth.save.inspect
  end

  def self.scopes(id)
    scoped("taken", ScopedBerth.new(code: "AB", yard: "east", track: 1))
    scoped("another yard", ScopedBerth.new(code: "AB", yard: "west", track: 1))
    scoped("no track", ScopedBerth.new(code: "a.c", yard: "east"))
    scoped("unchanged", ScopedBerth.find(id))
    berth = ScopedBerth.find(id)
    berth.track = 2
    scoped("another track", berth)
    berth = ScopedBerth.find(id)
    berth.yard = "west"
    scoped("moved", berth)
    berth = ScopedBerth.find(id)
    berth.code = "a.c"
    scoped("another code", berth)
  end

  def self.allowed
    nils("nil", NilBerth.new(code: nil))
    nils("empty", NilBerth.new(code: ""))
    nils("taken", NilBerth.new(code: "AB"))
    blanks("nil", BlankBerth.new(code: nil))
    blanks("empty", BlankBerth.new(code: ""))
    blanks("spaces", BlankBerth.new(code: "  "))
    blanks("taken", BlankBerth.new(code: "AB"))
  end

  def self.types
    first = TypedBerth.new(track: "7", price: "1.50", due: "2026-09-01 10:20:30 UTC", day: "2026-09-01", open: true, tags: ["a", "b"])
    puts "save: " + first.save.inspect
    typed("all taken", TypedBerth.new(track: 7.0, price: "1.5", due: "2026-09-01T10:20:30Z", day: "2026-09-01", open: "1", tags: ["a", "b"]))
    typed("none", TypedBerth.new(track: 8, price: "1.51", due: "2026-09-01 10:20:31 UTC", day: "2026-09-02", open: false, tags: ["a"]))
    typed("no number", TypedBerth.new(track: "x", tags: []))
  end
end

# == program
def shown(value)
  case value
  when Hash then "{" + value.map { |key, inner| key.to_s + ": " + shown(inner) }.join(", ") + "}"
  when Array then "[" + value.map { |inner| shown(inner) }.join(", ") + "]"
  when BSON::ObjectId then "id " + value.to_s
  when BSON::Decimal128 then "decimal " + value.to_s
  when Time then "time " + value.getutc.strftime("%Y-%m-%dT%H:%M:%S.%LZ")
  else value.inspect
  end
end

def id(last)
  BSON::ObjectId.from_string("00000000000000000000000" + last)
end

insert("berths", { "_id" => id("1"), "code" => "AB", "yard" => "east", "tr" => 1 })
insert("berths", { "_id" => id("2"), "code" => nil, "yard" => "west" })
insert("berths", { "_id" => id("3"), "code" => "", "yard" => "west", "tr" => 2 })
insert("berths", { "_id" => id("4"), "yard" => "east", "code" => "a.c" })
insert("scoped_berths", { "_id" => id("1"), "code" => "AB", "yard" => "east", "tr" => 1 })
insert("scoped_berths", { "_id" => id("2"), "code" => nil, "yard" => "west" })
insert("scoped_berths", { "_id" => id("3"), "code" => "", "yard" => "west", "tr" => 2 })
insert("scoped_berths", { "_id" => id("4"), "yard" => "east", "code" => "a.c" })
insert("nil_berths", { "_id" => id("1"), "code" => "AB", "yard" => "east", "tr" => 1 })
insert("nil_berths", { "_id" => id("2"), "code" => nil, "yard" => "west" })
insert("nil_berths", { "_id" => id("3"), "code" => "", "yard" => "west", "tr" => 2 })
insert("nil_berths", { "_id" => id("4"), "yard" => "east", "code" => "a.c" })
insert("blank_berths", { "_id" => id("1"), "code" => "AB", "yard" => "east", "tr" => 1 })
insert("blank_berths", { "_id" => id("2"), "code" => nil, "yard" => "west" })
insert("blank_berths", { "_id" => id("3"), "code" => "", "yard" => "west", "tr" => 2 })
insert("blank_berths", { "_id" => id("4"), "yard" => "east", "code" => "a.c" })
puts "== uniqueness of a new document"
UniquenessChecks.new_ones
puts "== uniqueness of a stored document"
UniquenessChecks.stored_ones(id("1"))
puts "== uniqueness in a scope"
UniquenessChecks.scopes(id("1"))
puts "== uniqueness with nil and blank allowed"
UniquenessChecks.allowed
puts "== uniqueness of each type"
UniquenessChecks.types

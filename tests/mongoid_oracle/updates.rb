# What Mongoid 9.1.1 does, says and sends when a stored document is changed,
# destroyed, deleted and loaded again. Needs the mongoid gem and a MongoDB
# server, on which it makes a database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/updates.rb > tests/mongoid_oracle/updates.expected
#
# tests/mongoid_persistence_mongo_runtime.rs gives an app the models below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_updates_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints the updates and deletes as they are sent.
class Sent
  def started(event)
    case event.command_name
    when "update" then event.command["updates"].each { |one| puts "  sends update " + shown(one["q"]) + " " + shown(one["u"]) }
    # Not the recording's own `delete_many`, which has no filter.
    when "delete" then event.command["deletes"].each { |one| puts "  sends delete " + shown(one["q"]) unless one["q"].empty? }
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

def collection(name)
  Mongoid.default_client[name]
end

puts "Recorded by updates.rb. Don't edit."

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :wt, as: :weight, type: Integer
  field :rate, type: Float
  field :price, type: BigDecimal
  field :sealed, type: Mongoid::Boolean
  field :due, type: Time
  field :day, type: Date
  field :owner, type: BSON::ObjectId
  field :tags, type: Array
  field :extra, type: Hash

  validates :name, presence: true
end

# == app/models/shelf.rb
class Shelf
  include Mongoid::Document
  field :name, type: String
  field :rows, type: Integer
  field :grade, type: String, default: "A"
  field :slots, type: Array, default: -> { [] }
  field :open, type: Mongoid::Boolean, default: false
end

# == app/models/crane.rb
class Crane
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :lifts, type: Integer

  validates :name, presence: true

  before_validation :say_before_validation
  before_save :say_before_save
  before_create :say_before_create
  before_update :say_before_update
  after_update :say_after_update
  after_save :say_after_save
  before_destroy :say_before_destroy
  after_destroy :say_after_destroy
  after_commit :say_after_commit
  after_initialize :say_after_initialize

  def say(what)
    puts "  " + what + " changed? " + changed?.to_s + ", new_record? " + new_record?.to_s + ", persisted? " + persisted?.to_s + ", destroyed? " + destroyed?.to_s
  end

  def say_before_validation
    say("before_validation")
  end

  def say_before_save
    say("before_save")
    throw :abort if name == "halted in before_save"
  end

  def say_before_create
    say("before_create")
    throw :abort if name == "halted in before_create"
  end

  def say_before_update
    say("before_update")
    throw :abort if name == "halted in before_update"
    self.lifts = 7 if name == "changed in before_update" || lifts == 6
  end

  def say_after_update
    say("after_update")
  end

  def say_after_save
    say("after_save")
  end

  def say_before_destroy
    say("before_destroy")
    throw :abort if name == "halted in before_destroy"
  end

  def say_after_destroy
    say("after_destroy")
  end

  def say_after_commit
    say("after_commit")
  end

  def say_after_initialize
    puts "  after_initialize " + name.inspect
  end
end

# == app/models/buoy.rb
class Buoy
  include Mongoid::Document
  field :name, type: String

  before_save :check
  before_destroy :check
  after_create_commit :say_created
  after_update_commit :say_updated
  after_destroy_commit :say_destroyed

  def check
    throw :abort if name == "halted"
  end

  def say_created
    puts "  after_create_commit"
  end

  def say_updated
    puts "  after_update_commit"
  end

  def say_destroyed
    puts "  after_destroy_commit"
  end
end

# == app/models/mark.rb
class Mark
  include Mongoid::Document
  include Mongoid::Timestamps::Updated
  field :text, type: String
end

# == app/models/entry.rb
class Entry
  include Mongoid::Document
  include Mongoid::Timestamps::Created
  field :text, type: String

  def inspect
    "the entry " + text.to_s
  end
end

# == program
ID = "64b7f0c2a1d3e4f5a6b7c8d9"
SOME = BSON::ObjectId.from_string(ID)

# `loaded` for one read back: the gem reads a decimal as a number, without its digits.
def shown(value, loaded = false)
  case value
  when Time then Time.now - value < 60 && Time.now - value > -60 ? "now" : value.getutc.strftime("%Y-%m-%dT%H:%M:%S.%3NZ")
  when BSON::ObjectId then value.to_s == ID ? "ID" : "an id"
  when BSON::Decimal128 then "decimal " + (loaded ? BigDecimal(value.to_s).to_s("F") : value.to_s)
  when BigDecimal then "decimal " + value.to_s("F")
  when Array then "[" + value.map { |item| shown(item, loaded) }.join(", ") + "]"
  when Hash then "{" + value.map { |key, item| key.to_s + ": " + shown(item, loaded) }.join(", ") + "}"
  else value.inspect
  end
end

def held(name)
  documents = []
  collection(name).find({}).each { |doc| documents.push(doc) }
  puts "  " + name + ": " + documents.length.to_s
  documents.each { |doc| puts "    " + shown(doc, true) }
end

def state(document)
  puts "  new_record? " + document.new_record?.to_s + ", persisted? " + document.persisted?.to_s + ", destroyed? " + document.destroyed?.to_s + ", changed? " + document.changed?.to_s + ", errors " + document.errors.to_a.inspect
end

def raised
  yield
  puts "  raises nothing"
rescue StandardError => e
  puts "  raises " + e.class.name.to_s, e.message.to_s.gsub(/[0-9a-f]{24}/, "<id>")
end

def saved(document)
  puts "  previous_changes of " + document.previous_changes.keys.inspect + ", changed " + document.changed.inspect
end

def refused
  yield
  puts "  raises nothing"
rescue StandardError => e
  puts "  raises " + e.class.name.to_s
end

def step(what)
  puts " " + what
  puts "  " + yield.to_s
end

def crate
  made = Crate.create!(name: "a", weight: 1, rate: 1.5, price: "1.0", sealed: true, due: Time.utc(2026, 1, 2, 3, 4, 5), day: Date.new(2026, 1, 2), owner: SOME, tags: ["x", { "deep" => [1, 2] }], extra: { "a" => 1, "b" => [1] })
  Crate.find(made.id)
end

puts "", "== update"
a = crate
step("one field") { a.update(name: "b") }
state(a)
step("two, not in the declared order") { a.update(rate: 2.5, name: "c") }
step("under its stored name and as text") { a.update("wt" => "2") }
step("nothing") { a.update({}) }
step("the same value") { a.update(name: "c", weight: "2", rate: 2.5) }
step("to nil") { a.update(weight: nil, rate: "", sealed: nil, due: nil, day: nil, owner: nil, tags: nil, extra: nil, price: nil) }
step("nil to nil") { a.update(weight: nil) }
step("back") { a.update(weight: 1, rate: 1, sealed: "0", due: Time.utc(2026, 1, 2), day: "2026-01-03", owner: ID, tags: [1], extra: { b: 1 }, price: 3) }
step("a timestamp given") { a.update(name: "d", updated_at: Time.utc(2026, 1, 2)) }
step("only a timestamp") { a.update(created_at: Time.utc(2026, 1, 2)) }
step("invalid") { a.update(name: "") }
state(a)
step("invalid still") { a.save }
step("made valid") { a.update(name: "e", weight: 5) }
state(a)
refused { a.update(nope: 1) }
held("crates")

puts "", "== update!"
b = crate
step("one field") { b.update!(name: "b") }
step("nothing") { b.update!({}) }
raised { b.update!(name: nil) }
state(b)
step("made valid") { b.update!(name: "c") }

puts "", "== update_attribute"
n = crate
puts "  " + n.update(name: "").to_s
state(n)
step("without validating") { n.update_attribute(:name, "") }
state(n)
step("the same value") { n.update_attribute("name", "") }
step("a save that validates") { n.save }
state(n)

puts "", "== save on a stored document"
c = crate
step("nothing changed") { c.save }
step("nothing changed, save!") { c.save! }
c.name = "b"
c.weight = 2
step("two fields") { c.save }
state(c)
puts "  " + c.previously_new_record?.to_s
c.name = "c"
step("save!") { c.save! }
c.name = "d"
c.name = "c"
state(c)
step("changed and changed back") { c.save }
c.name = "d"
c.weight = 3
c.name = "e"
step("changed twice") { c.save }
c.name = "e"
c.weight = 4
c.name = "f"
step("the same value first") { c.save }
c.name = nil
step("invalid") { c.save }
raised { c.save! }
step("invalid, without validation") { c.save(validate: false) }
state(c)
step("update_attribute") { c.update_attribute(:name, "") }
step("update_attribute, the same") { c.update_attribute(:name, "") }
c[:name] = "g"
c["wt"] = 9
step("by []=") { c.save }
c.attributes = { rate: 3.5 }
step("by attributes=") { c.save }
c.assign_attributes(rate: 4.5)
step("by assign_attributes") { c.save }

puts "", "== the document just created"
made = Crate.create!(name: "a", due: Time.at(1767322800, 123456, :usec), tags: [1])
step("nothing changed") { made.save }
step("one field") { made.update(name: "b") }
step("its own time") { made.update(due: Time.at(1767322800, 123456, :usec)) }
made.tags << 2
step("its list") { made.save }

puts "", "== what the last save changed"
last = crate
last.update(name: "b", wt: 2)
saved(last)
puts "  " + last.previous_changes["name"].inspect
last.name = "c"
saved(last)
last.name = "b"
puts "  " + last.save.to_s
saved(last)
last.update(name: "d")
saved(last)
last.reload
saved(last)
last.update(name: "e")
last.destroy
saved(last)

puts "", "== lists and hashes"
d = crate
d.tags << "y"
state(d)
step("a list, in place") { d.save }
state(d)
d.tags[1]["deep"] << 3
step("deep in a list") { d.save }
d.extra["c"] = nil
d.extra["b"].push(2)
step("a hash, in place") { d.save }
d.tags
d.extra
step("only read") { d.save }
d.tags << "z"
d.tags.pop
step("changed back in place") { d.save }
d.name = "b"
d.tags << "z"
d.weight = 2
step("between two fields") { d.save }
d.tags
d.name = "c"
d.tags << "w"
step("read before a field") { d.save }
d.tags = d.tags + ["v"]
step("assigned") { d.save }
d.extra = { "b" => [1, 2], "c" => nil, "a" => 1 }
step("a hash in another order") { d.save }
d.name = "c".dup
d.name << "!"
step("a String, in place") { d.save }
d.tags = [1, 2.0]
d.save
d.tags = [1.0, 2]
step("the same numbers of other classes") { d.save }
d[:tags] << 3
step("by []") { d.save }
d.attributes["tags"] << 4
step("by attributes") { d.save }
held("crates")

puts "", "== other types"
e = crate
step("the same values") { e.update(price: "1.0", due: Time.utc(2026, 1, 2, 3, 4, 5), day: "2026-01-02", owner: ID, sealed: "true", tags: ["x", { "deep" => [1, 2] }], extra: { a: 1, b: [1] }) }
step("the same decimal, with other digits") { e.update(price: "1.00") }
step("another decimal") { e.update(price: "1.10") }
step("a time by its microseconds") { e.update(due: Time.at(1767322800, 123456, :usec)) }
step("the same time again") { e.update(due: Time.at(1767322800, 123456, :usec)) }
step("int64") { e.update(weight: 2_147_483_648) }
step("the first decimal again") { e.update(price: "1.1") }
e = Crate.find(e.id)
e.price = 2
e.price = "1.1"
state(e)
step("Infinity") { e.update(rate: 1.0 / 0.0) }

puts "", "== remove_attribute"
f = crate
f.remove_attribute(:rate)
state(f)
puts "  " + f.rate.inspect + " " + f.has_attribute?(:rate).to_s
step("one") { f.save }
f.remove_attribute(:weight)
f.remove_attribute("tags")
f.name = "b"
step("two and a field") { f.save }
f.remove_attribute(:name)
f.name = "c"
step("removed, then assigned") { f.save }
f.remove_attribute(:name)
f.name = "c"
step("removed, then given its value back") { f.save }
f.rate = 2.5
f.remove_attribute(:rate)
step("assigned, then removed") { f.save }
f.remove_attribute(:rate)
step("one that is not there") { f.save }
f.update(name: "d")
step("and the next update") { f.update(rate: 1.5) }
unsaved = Crate.new(name: "n", weight: 1)
unsaved.remove_attribute(:weight)
step("of a new document") { unsaved.save }
held("crates")

puts "", "== defaults a stored document lacks"
collection("shelves").insert_one({ "_id" => SOME, "name" => "old" })
shelf = Shelf.find(ID)
state(shelf)
puts "  " + shelf.grade.inspect + " " + shelf.slots.inspect + " " + shelf.open.inspect
step("go in the next update") { shelf.update(rows: 3) }
step("and not in the one after") { shelf.update(rows: 4) }
held("shelves")
collection("shelves").insert_one({ "name" => "nulls", "grade" => nil, "slots" => nil, "open" => nil, "other" => [1], "rows" => "many" })
shelf = Shelf.all.to_a[1]
state(shelf)
step("null is a value") { shelf.save }
puts "  " + shelf.rows.inspect
shelf["other"] << 2
step("a list no field has") { shelf.save }
step("text in an Integer field") { shelf.update(rows: 0) }
held("shelves")

puts "", "== callbacks"
crane = Crane.create!(name: "a")
step("update") { crane.update(name: "b") }
step("nothing changed") { crane.save }
step("invalid") { crane.update(name: nil) }
step("changed in before_update") { crane.update(name: "changed in before_update") }
crane.update(name: "c", lifts: 6)
step("halted in before_save") { crane.update(name: "halted in before_save") }
state(crane)
step("halted in before_update") { crane.update(name: "halted in before_update") }
state(crane)
halted = Crane.new(name: "halted in before_save")
step("halted in before_save, a new one") { halted.save }
halted.name = "halted in before_create"
step("halted in before_create") { halted.save }
raised { crane.save! }
raised { crane.update!(lifts: 8) }
crane.reload
state(crane)
held("cranes")

puts "", "== only before_update changes something"
idle = Crane.create!(name: "a", lifts: 6)
step("nothing changed") { idle.save }
held("cranes")

puts "", "== commit callbacks"
step("a halted create") { Buoy.new(name: "halted").save }
buoy = Buoy.new(name: "a")
step("a create") { buoy.save }
buoy.name = "halted"
step("a halted update after it") { buoy.save }
step("a halted destroy after it") { buoy.destroy }
buoy.name = "b"
step("an update") { buoy.save }
buoy.name = "halted"
step("a halted update") { buoy.save }
step("a halted destroy") { buoy.destroy }
buoy.name = "c"
step("a destroy") { buoy.destroy }
step("a save after it") { buoy.save }

puts "", "== destroy"
gone = Crane.create!(name: "gone")
step("a stored document") { gone.destroy }
state(gone)
step("again") { gone.destroy }
raised { Crane.find(gone.id) }
step("save after it") { gone.save }
state(gone)
puts "  " + gone.name.inspect
refused { gone.name = "x" }
refused { gone.update(name: "x") }
refused { gone.remove_attribute(:name) }
kept = Crane.create!(name: "halted in before_destroy")
step("halted") { kept.destroy }
state(kept)
raised { kept.destroy! }
kept.name = "ready"
step("destroy!") { kept.destroy! }
state(kept)
unsaved = Crane.new(name: "never saved")
step("a new document") { unsaved.destroy }
state(unsaved)
held("cranes")

puts "", "== delete"
first = Crane.create!(name: "first")
Crane.create!(name: "second")
step("a stored document") { first.delete }
state(first)
step("again") { first.delete }
unsaved = Crane.new(name: "never saved")
step("a new document") { unsaved.delete }
state(unsaved)
held("cranes")

puts "", "== reload"
g = crate
other = Crate.find(g.id)
other.update(name: "z", weight: 8, tags: ["new"])
g.name = "mine"
g.rate = 9.5
g.valid?
puts "  " + g.reload.equal?(g).to_s
state(g)
puts "  " + g.name.inspect + " " + g.weight.inspect + " " + g.rate.inspect + " " + g.tags.inspect
step("nothing changed") { g.save }
other.remove_attribute(:weight)
other.save
g.reload
puts "  " + g.weight.inspect + " " + g.has_attribute?(:wt).to_s
g.name = nil
g.save
g.reload
state(g)
collection("shelves").delete_many({})
collection("shelves").insert_one({ "_id" => SOME, "name" => "old" })
shelf = Shelf.new
shelf.id = SOME
state(shelf.reload)
puts "  " + shelf.name.inspect + " " + shelf.grade.inspect
step("a default it lacks") { shelf.save }
collection("shelves").delete_many({})
collection("shelves").insert_one({ "_id" => SOME, "name" => "old", "grade" => 1, "note" => "no field's" })
shelf.reload
puts "  " + shelf.attributes.key?("note").to_s
collection("shelves").delete_many({})
collection("shelves").insert_one({ "_id" => SOME, "name" => "old", "grade" => 1 })
puts "  " + shelf.reload.attributes.key?("note").to_s
puts "  " + shelf["note"].inspect
other.destroy
raised { g.reload }
state(g)
puts "  " + g.name.inspect
raised { other.reload }
raised { Crate.new(name: "n").reload }

puts "", "== a document that is no longer there"
h = crate
Crate.find(h.id).delete
step("update") { h.update(name: "b") }
state(h)
step("destroy") { h.destroy }
held("crates")

puts "", "== another id"
i = crate
i.id = BSON::ObjectId.new
raised { i.save }
raised { i.update(name: "b") }
refused { i.reload }
j = crate
j.id = j.id.to_s
step("the same id as text") { j.save }

puts "", "== read-only"
k = crate
k.readonly!
k.name = "b"
raised { k.save }
raised { k.update(name: nil) }
raised { k.destroy }
raised { k.delete }
k.reload
puts "  " + k.readonly?.to_s
puts "  " + Crate.find(k.id).name.inspect
unsaved = Crate.new
unsaved.readonly!
raised { unsaved.save }

puts "", "== the timestamps"
mark = Mark.create!(text: "a")
step("updated_at alone") { mark.update(text: "b") }
entry = Entry.create!(text: "a")
step("created_at alone") { entry.update(text: "b") }
old = Crate.create!(name: "a", created_at: Time.utc(2026, 1, 2), updated_at: Time.utc(2026, 1, 2))
step("both") { old.update(name: "b") }
puts "  " + shown(old.created_at) + " " + shown(old.updated_at)

def inspected(document)
  puts "  " + document.inspect.gsub(document.id.to_s, "<id>")
end

puts "", "== inspect"
inspected(Crate.new)
full = Crate.new(name: "a \"b\"", weight: "1", rate: 1.5, price: "1.50", sealed: true, due: Time.new(2026, 1, 2, 3, 4, 5, "+02:00"), day: Date.new(2026, 1, 2), owner: SOME, tags: ["x", 1, nil], extra: { "a" => 1, b: [1] })
inspected(full)
inspected(Shelf.new(slots: [1]))
inspected(Shelf.new(name: nil, rows: "x"))
inspected(Entry.new(text: "a"))
loaded = Crate.find(crate.id)
loaded.remove_attribute(:created_at)
loaded.remove_attribute(:updated_at)
# A loaded one is a BigDecimal to the gem, and here the Decimal128 it is stored as.
loaded.price = "2.0"
inspected(loaded)
puts "  " + [Mark.new.inspect.length > 30].inspect

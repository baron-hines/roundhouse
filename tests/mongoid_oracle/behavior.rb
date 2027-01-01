# What Mongoid 9.1.1 does when a document is checked, runs its callbacks, tells
# what changed and is stamped. Needs the mongoid gem and a MongoDB server, on
# which it makes a database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/behavior.rb > tests/mongoid_oracle/behavior.expected
#
# tests/mongoid_model_behavior_mongo_runtime.rs gives an app the models below
# and runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_behavior_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints the writes as they are sent.
class Sent
  def started(event)
    case event.command_name
    when "insert" then event.command["documents"].each { |one| puts "  sends insert " + shown(one) }
    when "update" then event.command["updates"].each { |one| puts "  sends update " + shown(one["q"]) + " " + shown(one["u"]) }
    when "delete" then event.command["deletes"].each { |one| puts "  sends delete " + shown(one["q"]) }
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

puts "Recorded by behavior.rb. Don't edit."

# == app/models/order.rb
class Order
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :cargo, type: String
  field :tons, type: Integer
  field :rt, as: :rate, type: Float
  field :state, type: String, default: "empty"
  field :code, type: String
  field :sealed, type: Mongoid::Boolean, default: true
  field :tags, type: Array

  validates :cargo, :name, presence: true
  validates :tons, numericality: { greater_than: 0 }, allow_nil: true
  validates :rate, numericality: true, allow_nil: true
  validates :state, inclusion: { in: %w[empty full] }
  validates :code, length: { maximum: 3 }, format: { with: /\A[A-Z]*\z/, message: "needs capitals" }, allow_nil: true
  validates :sealed, presence: true
  validates :tags, length: { minimum: 2 }, allow_nil: true
  validates :name, exclusion: { in: %w[Ore] }, on: :create
  validates :name, exclusion: { in: %w[Sand] }, on: :update
  validate :no_coal

  def no_coal
    errors.add(:base, "No coal on Sundays") if name == "Coal"
  end

  def problems
    errors.full_messages
  end

  def told_of_errors
    puts "  count: " + errors.count.to_s
    puts "  attribute_names: " + errors.attribute_names.inspect
    puts "  [:name]: " + errors[:name].inspect
    puts "  full_messages_for: " + errors.full_messages_for(:code).inspect
    puts "  include?: " + errors.include?(:cargo).to_s + " " + errors.include?(:rate).to_s
    puts "  to_hash: " + errors.to_hash.inspect
    errors.add(:base, "By hand")
  end
end

# == app/models/traced.rb
class Traced
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :tons, type: Integer
  field :early, type: String
  field :late, type: String
  attr_accessor :stop_at, :raise_at, :look, :fill

  validates :name, presence: true

  after_initialize { ran("after_initialize") }
  before_validation { ran("before_validation") }
  after_validation { ran("after_validation") }
  before_save { ran("before_save") }
  after_save { ran("after_save") }
  before_create { ran("before_create") }
  after_create { ran("after_create") }
  before_update { ran("before_update") }
  after_update { ran("after_update") }
  before_destroy { ran("before_destroy") }
  after_destroy { ran("after_destroy") }
  before_save { ran("before_save, the second") }
  after_save { ran("after_save, the second") }
  before_save { self.early = "from before_save" if fill }
  before_create { self.late = "from before_create" if fill }
  before_update { self.late = "from before_update" if fill }
  after_commit { ran("after_commit") }
  after_commit { ran("after_commit, the second") }
  after_commit(on: :create) { ran("after_commit on create") }
  after_commit(on: :update) { ran("after_commit on update") }
  after_commit(on: :destroy) { ran("after_commit on destroy") }

  def ran(what)
    puts "  " + what + (look ? ": " + seen : "")
    throw :abort if stop_at == what
    raise "stopped" if raise_at == what
  end

  def seen
    "new_record? " + new_record?.to_s + ", persisted? " + persisted?.to_s + ", destroyed? " + destroyed?.to_s + ", changed " + changed.inspect +
      ", previous_changes of " + previous_changes.keys.inspect + ", updated_at " + (updated_at.nil? ? "nil" : "set")
  end

  def problems
    errors.full_messages
  end
end

# == app/models/wrapped.rb
class Wrapped
  include Mongoid::Document
  field :name, type: String
  field :note, type: String

  before_save :before
  around_save :about_save
  after_save :after

  def before
    puts "  before_save"
  end

  def after
    puts "  after_save"
  end

  def about_save
    puts "  around_save, before"
    self.note = "from around_save"
    yield
    puts "  around_save, after"
  end
end

# == app/models/wagon.rb
class Wagon
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :tons, type: Integer
  field :rt, as: :rate, type: Float
  field :due, type: Time

  def told(what)
    puts " " + what
    puts "  changed? " + changed?.to_s + " " + changed.inspect
    puts "  changes " + changes.keys.inspect + ", previous_changes " + previous_changes.keys.inspect
    puts "  name " + name_changed?.to_s + " " + name_was.inspect + " " + name_change.inspect + " " + will_save_change_to_name?.to_s
    puts "  name before " + name_previously_changed?.to_s + " " + name_previously_was.inspect + " " + name_previous_change.inspect
    puts "  name saved " + saved_change_to_name?.to_s + " " + saved_change_to_name.inspect + " " + name_before_last_save.inspect
    puts "  tons " + tons_changed?.to_s + " " + tons_was.inspect + " " + tons_previously_changed?.to_s
    puts "  rate " + rate_changed?.to_s + " " + rate_was.inspect + " " + rate_change.inspect
    puts "  rate before " + rate_previously_changed?.to_s + " " + rate_previously_was.inspect + " " + saved_change_to_rate?.to_s + " " + rate_previous_change.inspect
    puts "  by either name " + attribute_changed_at("rate") + " " + attribute_changed_at("rt")
  end

  def attribute_changed_at(name)
    attribute_changed?(name).to_s + " " + attribute_was(name).inspect
  end

  def forced
    name_will_change!
  end
end

# == program
def shown(value)
  case value
  when Time then Time.now - value < 60 && Time.now - value > -60 ? "now" : value.getutc.strftime("%Y-%m-%dT%H:%M:%S.%3NZ")
  when BSON::ObjectId then "an id"
  when Array then "[" + value.map { |item| shown(item) }.join(", ") + "]"
  when Hash then "{" + value.map { |key, item| key.to_s + ": " + shown(item) }.join(", ") + "}"
  else value.inspect
  end
end

def state(document)
  puts "  => new_record? " + document.new_record?.to_s + ", persisted? " + document.persisted?.to_s + ", destroyed? " + document.destroyed?.to_s +
    ", changed " + document.changed.inspect + ", errors " + document.problems.inspect
end

def step(what)
  puts " " + what
  puts "  -> " + yield.to_s
rescue StandardError => e
  puts "  raises " + e.class.name.to_s
end

def checked(what, order)
  puts "  " + what + ": " + order.valid?.to_s + " " + order.problems.inspect
end

def order
  Order.create!(name: "a", cargo: "b", tons: 1)
end

def traced
  Traced.create!(name: "a", tons: 1)
end

def stamps(wagon)
  puts "  created_at " + shown(wagon.created_at) + ", updated_at " + shown(wagon.updated_at)
end

LONG_AGO = Time.utc(2020, 1, 1)

puts "", "== validations"
checked("valid", Order.new(name: "Ore cars", cargo: "ore"))
checked("nothing given", Order.new)
checked("blanks", Order.new(name: " ", cargo: ""))
checked("name nil", Order.new(cargo: "ore", name: nil))
checked("tons 0", Order.new(name: "a", cargo: "b", tons: 0))
checked("tons 'abc'", Order.new(name: "a", cargo: "b", tons: "abc"))
checked("tons ''", Order.new(name: "a", cargo: "b", tons: ""))
checked("tons '5x'", Order.new(name: "a", cargo: "b", tons: "5x"))
checked("tons '1.5'", Order.new(name: "a", cargo: "b", tons: "1.5"))
checked("tons -1.5", Order.new(name: "a", cargo: "b", tons: -1.5))
checked("rate 'abc'", Order.new(name: "a", cargo: "b", rate: "abc"))
checked("state", Order.new(name: "a", cargo: "b", state: "broken"))
checked("state nil", Order.new(name: "a", cargo: "b", state: nil))
checked("code too long, and small", Order.new(name: "a", cargo: "b", code: "abcd"))
checked("sealed false", Order.new(name: "a", cargo: "b", sealed: false))
checked("sealed nil", Order.new(name: "a", cargo: "b", sealed: nil))
checked("one tag", Order.new(name: "a", cargo: "b", tags: ["a"]))
checked("name on create", Order.new(name: "Ore", cargo: "b"))
checked("name on update", Order.new(name: "Sand", cargo: "b"))
checked("base", Order.new(name: "Coal", cargo: "b"))
checked("many at once", Order.new(name: "", tons: -1, rate: "x", state: "broken", code: "abcd", sealed: nil))
stored = order
stored.name = "Ore"
checked("stored, name on create", stored)
stored.name = "Sand"
checked("stored, name on update", stored)

puts "", "== the errors object"
wrong = Order.new(name: "", tons: -1, code: "abcd")
puts "  before valid?: " + wrong.errors.any?.to_s + " " + wrong.errors.count.to_s
puts "  invalid?: " + wrong.invalid?.to_s
wrong.told_of_errors
puts "  added by hand: " + wrong.problems.last
wrong.attributes = { name: "a", cargo: "b", tons: 1, code: "A" }
puts "  made valid, before valid?: " + wrong.errors.count.to_s
puts "  after: " + wrong.valid?.to_s + " " + wrong.errors.count.to_s

puts "", "== saving an invalid document"
bad = Order.new(name: "", tons: 1)
step("save") { bad.save }
state(bad)
step("save!") { bad.save! }
state(bad)
step("without validating") { bad.save(validate: false) }
state(bad)
made = Order.create(name: "", tons: 1)
state(made)
step("create!") { Order.create!(name: "") }
fine = order
step("update") { fine.update(name: "", tons: 2) }
state(fine)
step("a valid update after it") { fine.update(name: "c") }
state(fine)
step("update!") { fine.update!(name: "", tons: 3) }
state(fine)
fine.reload
state(fine)

puts "", "== the order of callbacks"
puts " new"
one = Traced.new(name: "a")
step("valid?") { one.valid? }
step("create") { one.save }
state(one)
puts " an invalid one"
state(Traced.create)
one.name = "b"
step("changed") { one.save }
step("nothing changed") { one.save }
step("invalid") { one.update(name: "") }
puts " reload"
one.reload
one.tons = 9
step("without validating") { one.save(validate: false) }
step("update_attribute") { one.update_attribute(:tons, 10) }
puts " find"
Traced.find(one.id)
step("destroy") { one.destroy }
state(one)
puts " another"
two = traced
step("delete") { two.delete }
state(two)
puts " another"
two = traced
step("destroy!") { two.destroy! }

puts "", "== what a callback sees"
one = Traced.new(name: "a", tons: 1)
one.look = true
step("create") { one.save }
one.tons = 2
step("update") { one.save }
step("destroy") { one.destroy }

puts "", "== around_save"
one = Wrapped.new(name: "a")
step("create") { one.save }
one.name = "b"
step("update") { one.save }
step("nothing changed") { one.save }

puts "", "== throw :abort"
["before_validation", "before_save", "before_create", "before_save, the second"].each do |at|
  one = Traced.new(name: "a")
  one.stop_at = at
  step("a new document, at " + at) { one.save }
  state(one)
  step("save!") { one.save! }
end
["before_validation", "before_save", "before_update"].each do |at|
  one = traced
  one.stop_at = at
  step("a stored one, at " + at) { one.update(tons: 2) }
  state(one)
end
one = traced
one.stop_at = "before_update"
step("update!") { one.update!(tons: 2) }
one.stop_at = "before_destroy"
step("destroy") { one.destroy }
state(one)
step("destroy!") { one.destroy! }
["after_validation", "after_create", "after_save", "after_commit"].each do |at|
  one = Traced.new(name: "a")
  one.stop_at = at
  step("a new document, at " + at) { one.save }
  state(one)
end

puts "", "== an exception in a callback"
["before_save", "after_create", "after_save", "after_commit"].each do |at|
  one = Traced.new(name: "a")
  one.raise_at = at
  step("a new document, at " + at) { one.save }
  state(one)
end
one = traced
one.raise_at = "after_destroy"
step("destroy") { one.destroy }
state(one)

puts "", "== fields a callback assigns"
one = Traced.new(name: "a")
one.fill = true
step("create") { one.save }
one = traced
one.fill = true
step("update") { one.update(tons: 2) }
one = traced
one.fill = true
step("nothing changed before them") { one.save }

puts "", "== dirty tracking"
Wagon.new.told "new, nothing given"
wagon = Wagon.new(name: "a", tons: 1)
wagon.told "new"
wagon.save!
wagon.told "after create"
wagon = Wagon.find(wagon.id)
wagon.told "loaded"
wagon.name = "b"
wagon.told "assigned"
wagon.name = "c"
wagon.told "assigned again"
wagon.name = "a"
wagon.told "changed back"
wagon.save!
wagon.told "saved, changed back"
wagon.name = "b"
wagon.rate = 1.5
wagon.save!
wagon.told "saved"
wagon.save!
wagon.told "saved again, nothing changed"
wagon.tons = 3
wagon.told "assigned after a save"
wagon.reload
wagon.told "reloaded"
wagon.tons = "1"
wagon.told "the same value as text"
wagon.tons = "abc"
wagon.told "text that is no number"
wagon.reload
wagon.name = nil
wagon.told "assigned nil"
wagon.reload
wagon.name << "!"
wagon.told "a String changed in place"
wagon.reload
wagon.name = "z"
puts "  changes " + shown(wagon.changes)
wagon.save!
puts "  previous_changes " + shown(wagon.previous_changes)
wagon.forced
wagon.told "said to change"
wagon.reload
wagon.name = "y"
wagon.destroy
wagon.told "destroyed"

puts "", "== timestamps"
wagon = Wagon.new(name: "a")
stamps(wagon)
step("create") { wagon.save! }
stamps(wagon)
puts "  both the same: " + (wagon.created_at == wagon.updated_at).to_s
puts "  to the millisecond, as loaded: " + (Wagon.find(wagon.id).updated_at.usec % 1000).to_s
step("updated_at given") { wagon.update!(name: "c", updated_at: LONG_AGO) }
stamps(wagon)
step("nothing changed") { wagon.save! }
stamps(wagon)
wagon.name = "b"
wagon.name = "c"
step("changed back") { wagon.save! }
stamps(wagon)
step("updated_at alone") { wagon.update!(updated_at: Time.utc(2021, 1, 1)) }
stamps(wagon)
step("created_at") { wagon.update!(created_at: Time.utc(2019, 1, 1)) }
stamps(wagon)
step("created_at given to a new one") { Wagon.new(name: "a", created_at: LONG_AGO).save! }
step("updated_at given to a new one") { Wagon.new(name: "a", updated_at: LONG_AGO).save! }
step("both given to a new one") { Wagon.new(name: "a", updated_at: LONG_AGO, created_at: LONG_AGO).save! }
step("both given nil") { Wagon.new(name: "a", created_at: nil, updated_at: nil).save! }
invalid = Order.new
invalid.save
puts "  an invalid one: " + shown(invalid.created_at) + " " + shown(invalid.updated_at)

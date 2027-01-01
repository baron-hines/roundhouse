# What Mongoid 9.1.1 does with belongs_to, has_many and has_one: what it sends,
# says and leaves stored. Needs the mongoid gem and a MongoDB server, on which
# it makes a database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/referenced.rb > tests/mongoid_oracle/referenced.expected
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_referenced_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

NAMES = {}
def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| "#{k}: #{shown(v)}" }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId then NAMES.fetch(value, "an id")
  else value.inspect
  end
end

# Prints every command on a collection as it is sent.
class Sent
  def started(event)
    c = event.command
    case event.command_name
    when "find" then puts "  sends find " + c["find"] + " " + shown(c["filter"] || {}) + %w[sort limit skip projection singleBatch].filter_map { |k| " #{k} #{shown(c[k])}" if c.key?(k) }.join
    when "insert" then c["documents"].each { |one| puts "  sends insert " + c["insert"] + " " + shown(one) }
    when "update" then c["updates"].each { |one| puts "  sends update " + c["update"] + " " + shown(one["q"]) + " " + shown(one["u"]) + (one["multi"] ? " multi" : "") }
    when "delete" then c["deletes"].each { |one| puts "  sends delete " + c["delete"] + " " + shown(one["q"]) + " limit " + one["limit"].to_s }
    when "aggregate" then puts "  sends aggregate " + c["aggregate"] + " " + shown(c["pipeline"])
    when "count", "distinct" then puts "  sends " + event.command_name + " " + shown(c.slice("query", "key"))
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

puts "Recorded by referenced.rb. Don't edit."

class Train
  include Mongoid::Document
  field :number, type: String
  validates :number, presence: true
  has_many :cars
  has_one :engine
end

class Car
  include Mongoid::Document
  field :name, type: String
  validates :name, presence: true
  belongs_to :train
end

class Engine
  include Mongoid::Document
  field :name, type: String
  belongs_to :train, optional: true
end

# Other names, and an owner that may be missing.
class Yard
  include Mongoid::Document
  field :name, type: String
  has_many :wagons, class_name: "Wagon", foreign_key: :home_id, inverse_of: :home
end

class Wagon
  include Mongoid::Document
  field :name, type: String
  belongs_to :home, class_name: "Yard", foreign_key: :home_id, inverse_of: :wagons, optional: true
end

# The key of a has_many that gives none. Mongoid takes it from the name of the belongs_to it finds.
class Depot
  include Mongoid::Document
  has_many :found, class_name: "Crate"
  has_many :named, class_name: "Crate", inverse_of: :keeper
  has_many :unread, class_name: "Crate", inverse_of: :nobody
  has_many :ambiguous, class_name: "Sack"
  has_many :none, class_name: "Loose"
  has_many :keyed, class_name: "Tin"
  has_one :one, class_name: "Crate"
end

class Crate
  include Mongoid::Document
  belongs_to :home, class_name: "Depot", optional: true
end

class Sack
  include Mongoid::Document
  belongs_to :from, class_name: "Depot", optional: true
  belongs_to :to, class_name: "Depot", optional: true
end

class Loose
  include Mongoid::Document
end

# Its key is not the one its name gives.
class Tin
  include Mongoid::Document
  belongs_to :shed, class_name: "Depot", foreign_key: :depot_ref, optional: true
end

# One owner and one owned class for each `dependent:`.
%w[destroy delete_all nullify restrict_with_error restrict_with_exception].each do |how|
  name = how.camelize
  Object.class_eval <<~RUBY
    class Of#{name}
      include Mongoid::Document
      field :name, type: String
      has_many :parts, class_name: "Part#{name}", inverse_of: :owner, dependent: :#{how}
      before_destroy { puts "  before_destroy owner" }
      after_destroy { puts "  after_destroy owner" }
    end
    class Part#{name}
      include Mongoid::Document
      field :name, type: String
      belongs_to :owner, class_name: "Of#{name}", inverse_of: :parts, optional: true
      before_destroy { puts "  before_destroy " + name.to_s }
      after_destroy { puts "  after_destroy " + name.to_s }
    end
  RUBY
end

def part(name)
  puts
  puts "== " + name
  NAMES.clear
  Mongoid.default_client.database.collections.each(&:drop)
  yield
end

def step(name)
  puts " " + name
  r = yield
  puts "  " + told(r)
rescue StandardError => e
  puts "  raises " + e.class.name + ": " + NAMES.reduce(e.message.lines.map(&:strip).reject(&:empty?).first(2).join(" | ")) { |m, (id, n)| m.gsub(id.to_s, n) }.gsub(/\h{24}/, "an id").gsub(/ #<.*/, " ...")
end

def told(r)
  case r
  # A loaded owner is a proxy, which `Mongoid::Document ===` doesn't match.
  when ->(x) { x.respond_to?(:attributes) && x.respond_to?(:new_record?) } then r.class.name + " " + r.attributes.values_at("name", "number").compact.first.to_s + (r.new_record? ? " (new)" : "")
  when nil, true, false, String, Symbol, Numeric then r.inspect
  when BSON::ObjectId, Hash then shown(r)
  else r.respond_to?(:map) ? "[" + r.map { |x| told(x) }.join(", ") + "]" : r.class.name
  end
end

def named(id, doc)
  NAMES[doc.id] = id
  doc
end

part "belongs_to" do
  t = named("T1", Train.create!(number: "1"))
  u = named("T2", Train.create!(number: "2"))
  step("fields") { Car.fields.keys.join(" ") + ", " + Car.fields["train_id"].type.to_s }
  step("missing owner") { c = Car.new(name: "a"); [c.valid?, c.errors.full_messages.join("; "), c.errors.attribute_names.join(" ")] }
  step("both missing, in order") { c = Car.new; c.valid?; c.errors.full_messages }
  step("an id of nobody") { c = Car.new(name: "a", train_id: BSON::ObjectId.new); [c.valid?, c.errors.full_messages.join("; ")] }
  step("optional") { Engine.new(name: "e").valid? }
  step("save by object") { named("C1", Car.new(name: "a", train: t)).save }
  step("save by id") { named("C2", Car.new(name: "b", train_id: t.id)).save }
  step("save by text id") { named("C3", Car.new(name: "c", train_id: t.id.to_s)).save }
  step("a bad text id") { Car.new(name: "c", train_id: "nope").train_id }
  step("a blank id") { Car.new(name: "c", train_id: "").train_id }
  step("load") { Car.find_by(name: "a").train }
  step("load twice") { c = Car.find_by(name: "a"); c.train; c.train }
  step("an update without loading the owner") { Car.find_by(name: "a").update(name: "a2") }
  step("an update after loading it") { c = Car.find_by(name: "a2"); c.train; c.update(name: "a") }
  step("assign an object") { c = Car.find_by(name: "a"); c.train = u; [c.train_id, c.changed.join(" "), c.save] }
  step("assign an id") { c = Car.find_by(name: "a"); c.train; c.train_id = t.id; [c.train, c.save] }
  step("assign nil") { c = Car.find_by(name: "a"); c.train = nil; [c.train_id, c.changed.join(" "), c.save, c.errors.full_messages.join("; ")] }
  step("the id without an owner stored") { Car.collection.insert_one(name: "z", train_id: BSON::ObjectId.new); Car.find_by(name: "z").train }
  step("no id") { Engine.new.train }
  step("where by object id") { Car.where(train_id: t.id).to_a }
  step("where by object") { Car.where(train: t).to_a }
  step("assign another class") { Car.new.train = Engine.new; "assigned" }
  step("a new owner is not saved") { c = Car.new(name: "n", train: named("T3", Train.new(number: "3"))); [c.valid?, c.save, c.train.new_record?, c.errors.full_messages.join("; ")] }
  step("an invalid owner") { c = Car.new(name: "n", train: Train.new); [c.valid?, c.errors.full_messages.join("; ")] }
  step("build_train") { c = Car.new(name: "q"); b = c.build_train(number: "9"); [b, c.train_id == b.id] }
  step("create_train") { c = Car.new(name: "q"); b = c.create_train(number: "9"); [b, c.train_id == b.id] }
  step("train?, has_train?") { [Car.new.train?, Car.new(train: t).has_train?] }
  step("reload forgets it") { c = Car.find_by(name: "b"); c.train; c.reload; c.train }
  step("as_json") { Car.find_by(name: "b").as_json.keys.join(" ") }
end

part "has_many" do
  t = named("T1", Train.create!(number: "1"))
  u = named("T2", Train.create!(number: "2"))
  %w[a b c].each_with_index { |n, i| named("C#{i + 1}", Car.create!(name: n, train: t)) }
  fresh = -> { Train.find(t.id) }
  step("its class") { fresh.call.cars.class.name + " " + fresh.call.cars.is_a?(Array).to_s }
  step("to_a") { fresh.call.cars.to_a }
  step("each, twice") { x = fresh.call; x.cars.each(&:name); x.cars.map(&:name) }
  step("size") { fresh.call.cars.size }
  step("length") { fresh.call.cars.length }
  step("count") { fresh.call.cars.count }
  step("count, loaded") { x = fresh.call; x.cars.to_a; [x.cars.size, x.cars.count] }
  step("empty?") { fresh.call.cars.empty? }
  step("any?") { fresh.call.cars.any? }
  step("exists?") { fresh.call.cars.exists? }
  step("present?") { fresh.call.cars.present? }
  step("first") { fresh.call.cars.first }
  step("last") { fresh.call.cars.last }
  step("find") { fresh.call.cars.find(NAMES.key("C2")) }
  step("find another's") { Car.create!(name: "other", train: u); fresh.call.cars.find(Car.find_by(name: "other").id) }
  step("where") { fresh.call.cars.where(name: "b").to_a }
  step("order_by") { fresh.call.cars.order_by(name: :desc).limit(2).to_a }
  step("pluck") { fresh.call.cars.pluck(:name) }
  step("the child's owner is set") { x = fresh.call; x.cars.first.train.equal?(x) }
  step("cars_ids") { fresh.call.car_ids }
  step("build") { x = fresh.call; c = named("C4", x.cars.build(name: "d")); [c, c.train_id, x.cars.size, c.save, x.cars.size] }
  step("new, then the owner saved") { x = fresh.call; named("C5", x.cars.new(name: "e")); [x.save, x.cars.map(&:new_record?).tally.inspect] }
  step("create") { x = fresh.call; c = x.cars.create(name: "f"); [c, x.cars.size] }
  step("create, invalid") { x = fresh.call; c = x.cars.create; [c, c.errors.full_messages.join("; ")] }
  step("create!, invalid") { fresh.call.cars.create! }
  step("<< a new one") { x = fresh.call; x.cars << Car.new(name: "g"); "done" }
  step("<< a stored one of another") { x = fresh.call; x.cars << Car.find_by(name: "other"); "done" }
  step("<< two") { x = fresh.call; x.cars.push([Car.new(name: "h"), Car.new(name: "i")]); "done" }
  step("a new owner's build, then save") { n = named("T4", Train.new(number: "4")); n.cars.build(name: "j"); r = n.save; [r, n.cars.first.new_record?, Car.where(name: "j").count] }
  step("a new owner's <<") { n = named("T5", Train.new(number: "5")); n.cars << Car.new(name: "k"); [n.cars.size, n.cars.first.new_record?] }
  step("a new owner's create") { n = Train.new(number: "6"); n.cars.create(name: "l") }
  step("an invalid child stops the owner's save") { n = Train.new(number: "7"); n.cars.build; [n.valid?, n.errors.full_messages.join("; "), n.save] }
  step("delete one") { x = fresh.call; c = x.cars.find_by(name: "a"); [x.cars.delete(c), x.cars.size, c.train_id, c.persisted?] }
  step("replace with nothing") { x = Train.find(u.id); Car.create!(name: "m", train: u); x.cars = []; x.cars.size }
  step("replace with others") { x = fresh.call; x.cars = [Car.find_by(name: "b"), Car.new(name: "new")]; x.cars.map(&:name).join(" ") }
  step("delete_all") { x = Train.find(NAMES.key("T4")); [x.cars.delete_all, x.cars.size] }
  step("destroy_all") { [fresh.call.cars.destroy_all, Car.where(train_id: t.id).count] }
  step("reload forgets them") { x = fresh.call; x.cars.to_a; Car.create!(name: "late", train_id: t.id); a = x.cars.size; x.reload; [a, x.cars.size] }
  step("cars(true)") { fresh.call.cars(true) }
end

part "has_one" do
  t = named("T1", Train.create!(number: "1"))
  fresh = -> { Train.find(t.id) }
  step("none") { fresh.call.engine }
  step("none, twice") { x = fresh.call; x.engine; x.engine }
  step("build") { x = fresh.call; e = named("E1", x.build_engine(name: "a")); [e, e.train_id, e.save] }
  step("load") { fresh.call.engine }
  step("load, twice") { x = fresh.call; x.engine; x.engine }
  step("the child's owner is set") { x = fresh.call; x.engine.train.equal?(x) }
  step("create over another") { named("E2", fresh.call.create_engine(name: "b")) }
  step("the first one now") { Engine.find_by(name: "a").train_id }
  step("assign a new one") { x = fresh.call; x.engine = named("E3", Engine.new(name: "c")); [x.engine, x.engine.new_record?] }
  step("assign nil") { x = fresh.call; x.engine = nil; [x.engine, Engine.count] }
  step("a new owner's") { n = named("T2", Train.new(number: "2")); n.engine = Engine.new(name: "d"); [n.engine.new_record?, n.save, n.engine.new_record?, Engine.where(train_id: n.id).count] }
  step("has_engine?") { [fresh.call.has_engine?, fresh.call.engine?] }
end

part "other names" do
  y = named("Y1", Yard.create!(name: "north"))
  step("build") { y.wagons.build(name: "a").save }
  step("load") { Yard.find(y.id).wagons.to_a }
  step("back") { Wagon.find_by(name: "a").home }
  step("optional") { named("W2", Wagon.new(name: "b")).save }
  step("the saved order") { Wagon.collection.find(name: "a").first.keys.join(" ") }
end

part "keys not given" do
  %w[found named unread ambiguous none keyed one].each { |r| step(r) { Depot.relations[r].foreign_key } }
  step("the belongs_to's own") { [Crate.fields.keys.join(" "), Tin.fields.keys.join(" ")] }
  step("required: false") { Class.new { include Mongoid::Document; def self.name = "R1"; belongs_to :train, required: false }.new.valid? }
  step("required: true beside optional: true") { Class.new { include Mongoid::Document; def self.name = "R2"; belongs_to :train, required: true, optional: true }.new.valid? }
  step("an unknown option") { Class.new { include Mongoid::Document; def self.name = "R3"; has_many :cars, through: :trains } }
  step("dependent: :delete") { Class.new { include Mongoid::Document; def self.name = "R4"; has_many :cars, dependent: :delete } }
  step("a taken name") { Class.new { include Mongoid::Document; def self.name = "R5"; has_many :attributes } }
end

%w[destroy delete_all nullify restrict_with_error restrict_with_exception].each do |how|
  part "dependent " + how do
    owner = Object.const_get("Of" + how.camelize)
    child = Object.const_get("Part" + how.camelize)
    o = named("O1", owner.create!(name: "o"))
    named("P1", child.create!(name: "p1", owner: o))
    named("P2", child.create!(name: "p2", owner: o))
    step("destroy") { x = owner.find(o.id); r = x.destroy; [r, x.destroyed?, x.errors.full_messages.join("; ")] }
    step("left") { [owner.count, child.count, child.all.map { |c| shown(c.owner_id) }.join(" ")] }
    e = named("O2", owner.create!(name: "empty"))
    step("destroy with none") { [owner.find(e.id).destroy, owner.where(name: "empty").count] }
    d = named("O3", owner.create!(name: "deleted"))
    child.create!(name: "p3", owner: d)
    step("delete") { owner.find(d.id).delete }
    step("left") { [owner.where(name: "deleted").count, child.where(name: "p3").count] }
  end
end

part "no dependent" do
  t = named("T1", Train.create!(number: "1"))
  named("C1", Car.create!(name: "a", train: t))
  step("destroy the owner") { Train.find(t.id).destroy }
  step("the child") { c = Car.find_by(name: "a"); [c.train_id, c.train, c.valid?] }
end

part "includes" do
  t = named("T1", Train.create!(number: "1"))
  u = named("T2", Train.create!(number: "2"))
  named("T3", Train.create!(number: "3"))
  named("C1", Car.create!(name: "a", train: t)); named("C2", Car.create!(name: "b", train: u)); named("C3", Car.create!(name: "c", train: t))
  named("E1", Engine.create!(name: "e", train: u)); named("E2", Engine.create!(name: "free"))
  step("belongs_to") { Car.includes(:train).map { |c| c.name + c.train.number } }
  step("has_many") { Train.includes(:cars).map { |x| x.number + x.cars.map(&:name).join } }
  step("has_one") { Train.includes(:engine).map { |x| x.number + x.engine&.name.to_s } }
  step("two") { Train.includes(:cars, :engine).map { |x| x.number + x.cars.size.to_s + x.engine&.name.to_s } }
  step("no owner") { Engine.includes(:train).map { |x| x.name + x.train&.number.to_s } }
  step("where and order") { Car.where(name: { "$ne" => "b" }).includes(:train).order_by(name: :desc).map { |c| c.name + c.train.number } }
  step("first") { Car.includes(:train).first.train }
  step("nothing found") { Car.where(name: "x").includes(:train).to_a }
  step("count") { Car.includes(:train).count }
  step("unknown") { Car.includes(:nope).to_a }
end

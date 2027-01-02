# What Mongoid 9.1.1 sends and answers when an app loads, assigns, builds and
# removes the documents of a belongs_to, a has_one and a has_many. Needs the
# mongoid gem and a MongoDB server, on which it makes a database of its own and
# drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/loading.rb > tests/mongoid_oracle/loading.expected
#
# tests/mongoid_referenced_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it. referenced.rb has what only Mongoid is
# asked.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_loading_#{Process.pid}"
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

puts "Recorded by loading.rb. Don't edit."

# == app/models/train.rb
class Train
  include Mongoid::Document
  field :number, type: String
  validates :number, presence: true
  has_many :cars
  has_one :engine

  def label
    "Train " + number.to_s + (new_record? ? " (new)" : "")
  end

  def car_names
    cars.map(&:name)
  end
end

# == app/models/car.rb
class Car
  include Mongoid::Document
  field :name, type: String
  validates :name, presence: true
  belongs_to :train

  def label
    "Car " + name.to_s + (new_record? ? " (new)" : "")
  end
end

# == app/models/engine.rb
class Engine
  include Mongoid::Document
  field :name, type: String
  belongs_to :train, optional: true

  def label
    "Engine " + name.to_s + (new_record? ? " (new)" : "")
  end
end

# == app/models/yard.rb
class Yard
  include Mongoid::Document
  field :name, type: String
  has_many :wagons, class_name: "Wagon", foreign_key: :home_id, inverse_of: :home
end

# == app/models/wagon.rb
class Wagon
  include Mongoid::Document
  field :name, type: String
  belongs_to :home, class_name: "Yard", foreign_key: :home_id, inverse_of: :wagons, optional: true
end

# == app/models/names.rb
class Names
  def self.all
    @all ||= {}
  end

  def self.give(id, name)
    all[id.to_s] = name
  end

  def self.of(id)
    all.fetch(id.to_s, "an id")
  end
end

# == app/models/owner_steps.rb
class OwnerSteps
  def self.told(title, text)
    puts "  " + title + ": " + text
  end

  def self.owner(car)
    found = car.train
    found.nil? ? "nobody" : found.label
  end

  def self.prepare
    t = Train.create!(number: "1")
    Names.give(t.id, "T1")
    u = Train.create!(number: "2")
    Names.give(u.id, "T2")
    a = Car.new(name: "a", train: t)
    Names.give(a.id, "C1")
    told("save by object", a.save.to_s)
    b = Car.new(name: "b", train_id: t.id)
    Names.give(b.id, "C2")
    told("save by id", b.save.to_s)
    c = Car.new(name: "c", train_id: t.id.to_s)
    Names.give(c.id, "C3")
    told("save by text id", c.save.to_s)
  end

  def self.checks
    car = Car.new
    told("both missing", car.valid?.to_s + " " + car.errors.full_messages.join("; "))
    car = Car.new(name: "a", train_id: Train.new.id)
    told("an id of nobody", car.valid?.to_s + " " + car.errors.full_messages.join("; "))
    told("an optional one", Engine.new(name: "e").valid?.to_s)
    car = Car.new(name: "n", train: Train.new)
    told("an invalid new owner", car.valid?.to_s + " " + car.errors.full_messages.join("; "))
    owner = Train.find_by(number: "1")
    owner.number = nil
    car = Car.new(name: "n", train: owner)
    told("an owner made invalid", car.valid?.to_s + " " + car.errors.full_messages.join("; "))
  end

  def self.loads
    car = Car.find_by(name: "a")
    told("load", owner(car))
    told("again", owner(car))
    car.reload
    told("after a reload", owner(car))
    told("no id", owner(Car.new))
    told("train?", Car.new.train?.to_s + " " + car.train?.to_s + " " + car.has_train?.to_s)
    told("update without loading it", Car.find_by(name: "b").update(name: "b2").to_s)
    told("where by object", Car.where(train: Train.find_by(number: "1")).map(&:name).join(" "))
  end

  def self.assigns
    u = Train.find_by(number: "2")
    car = Car.find_by(name: "a")
    car.train = u
    told("assign an object", Names.of(car.train_id) + " " + car.changed.join(" ") + " " + car.save.to_s)
    t = Train.find_by(number: "1")
    car.train_id = t.id
    told("assign an id", owner(car) + " " + car.save.to_s)
    car = Car.find_by(name: "a")
    car.train = nil
    told("assign nil", car.train_id.inspect + " " + car.save.to_s + " " + car.errors.full_messages.join("; "))
    car = Car.new(name: "q")
    built = car.build_train(number: "9")
    told("build_train", built.label + " " + (car.train_id == built.id).to_s)
    made = car.create_train(number: "8")
    told("create_train", made.label + " " + car.label)
    car = Car.new(name: "n", train: Train.new(number: "3"))
    told("a new owner is not saved", car.save.to_s + " " + owner(car))
  end
end

# == app/models/list_steps.rb
class ListSteps
  def self.told(title, text)
    puts "  " + title + ": " + text
  end

  def self.named(car)
    car.nil? ? "none" : car.label
  end

  def self.fresh
    Train.find(Train.where(number: "1").first.id)
  end

  def self.prepare
    t = Train.create!(number: "1")
    Names.give(t.id, "T1")
    u = Train.create!(number: "2")
    Names.give(u.id, "T2")
    %w[a b c].each do |name|
      car = Car.new(name: name, train: t)
      Names.give(car.id, "C-" + name)
      car.save!
    end
    other = Car.new(name: "other", train: u)
    Names.give(other.id, "C-other")
    other.save!
    told("the owner has them", t.cars.size.to_s + " " + t.cars.to_a.size.to_s)
  end

  def self.reads
    x = fresh
    told("to_a", x.cars.to_a.map(&:name).join(" "))
    told("again", x.cars.map { |car| car.name.to_s.upcase }.join(" "))
    told("each", x.car_names.join(" "))
    told("size, loaded", x.cars.size.to_s + " " + x.cars.count.to_s)
    told("empty?, loaded", x.cars.empty?.to_s + " " + x.cars.any?.to_s)
    told("first and last, loaded", named(x.cars.first) + " " + named(x.cars.last))
    x = fresh
    told("size", x.cars.size.to_s + " " + x.cars.length.to_s + " " + x.cars.count.to_s)
    told("empty?", x.cars.empty?.to_s + " " + x.cars.any?.to_s + " " + x.cars.present?.to_s + " " + x.cars.exists?.to_s)
    told("first", named(x.cars.first))
    told("last", named(x.cars.last))
    told("its owner", x.cars.first.train.equal?(x).to_s)
    told("where", x.cars.where(name: "b").map(&:name).join(" "))
    told("order_by", x.cars.order_by(name: :desc).limit(2).map(&:name).join(" "))
    told("pluck", x.cars.pluck(:name).join(" "))
    told("car_ids", x.car_ids.map { |id| Names.of(id) }.join(" "))
    told("find_by", named(x.cars.find_by(name: "c")))
    id = Car.find_by(name: "b").id
    told("find", named(x.cars.find(id)))
    told("size after a find", x.cars.size.to_s)
    begin
      x.cars.find(Car.find_by(name: "other").id)
    rescue Mongoid::Errors::DocumentNotFound
      told("find another's", "not found")
    end
    told("include?", x.cars.include?(Car.find_by(name: "a")).to_s)
    x = Train.find_by(number: "2")
    told("select", x.cars.select { |car| car.name == "other" }.size.to_s)
    x = fresh
    told("at", named(x.cars[1]) + " " + x.cars[9].nil?.to_s)
  end

  def self.builds
    x = fresh
    car = x.cars.build(name: "d")
    Names.give(car.id, "C-d")
    told("build", named(car) + " " + Names.of(car.train_id) + " " + x.cars.size.to_s)
    told("first and last when built", named(x.cars.first) + " " + named(x.cars.last))
    told("the owner's save", x.save.to_s + " " + car.new_record?.to_s)
    told("its own", car.save.to_s + " " + x.cars.size.to_s)
    car = x.cars.create(name: "e")
    Names.give(car.id, "C-e")
    told("create", named(car) + " " + x.cars.to_a.map(&:name).join(" "))
    car = x.cars.create
    told("create an invalid one", named(car) + " " + car.errors.full_messages.join("; "))
    told("the owner then", x.valid?.to_s + " " + x.errors.full_messages.join("; "))
    begin
      fresh.cars.create!
    rescue Mongoid::Errors::Validations => e
      told("create! an invalid one", e.class.name.to_s)
    end
  end

  def self.adds
    x = fresh
    car = Car.new(name: "g")
    Names.give(car.id, "C-g")
    x.cars << car
    told("<<", car.new_record?.to_s + " " + Names.of(car.train_id))
    x.cars << Car.find_by(name: "other")
    h = Car.new(name: "h")
    i = Car.new(name: "i")
    Names.give(h.id, "C-h")
    Names.give(i.id, "C-i")
    x.cars.push(h, i)
    told("push two", x.cars.to_a.map(&:name).join(" "))
  end

  def self.new_owners
    x = Train.new(number: "4")
    Names.give(x.id, "T4")
    car = x.cars.build(name: "j")
    Names.give(car.id, "C-j")
    told("save with a built one", x.save.to_s + " " + car.new_record?.to_s)
    x = Train.new(number: "5")
    Names.give(x.id, "T5")
    car = Car.new(name: "k")
    Names.give(car.id, "C-k")
    x.cars << car
    told("<< to a new one", x.cars.size.to_s + " " + car.new_record?.to_s)
    begin
      x.cars.create(name: "l")
    rescue Mongoid::Errors::UnsavedDocument => e
      told("create of a new one", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    end
    x = Train.new(number: "6")
    x.cars.build
    told("an invalid built one", x.save.to_s + " " + x.errors.full_messages.join("; "))
    x = Train.new
    car = x.cars.build(name: "m")
    told("each asks the other", car.valid?.to_s + " " + car.errors.full_messages.join("; ") + ", " + x.valid?.to_s + " " + x.errors.full_messages.join("; "))
    w = Car.new(name: "w")
    Names.give(w.id, "C-w")
    told("create with cars", named(w) + " " + Train.create!(number: "7", cars: [w]).label + " " + named(w))
  end

  def self.removes
    x = fresh
    car = Car.find_by(name: "a")
    removed = x.cars.delete(car)
    told("delete a required one", named(removed) + " " + car.train_id.inspect + " " + x.cars.size.to_s)
    told("delete a stranger", named(x.cars.delete(Car.new(name: "s"))))
    b = Car.find_by(name: "b")
    fresh_one = Car.new(name: "new")
    Names.give(fresh_one.id, "C-new")
    x.cars = [b, fresh_one]
    told("replace", x.cars.map(&:name).join(" "))
    told("the others", Car.where(name: "c").first.train_id.inspect)
    x.car_ids = [b.id.to_s, ""]
    told("car_ids=", x.cars.map(&:name).join(" "))
    x = Train.find_by(number: "4")
    told("delete_all", x.cars.delete_all.to_s + " " + x.cars.size.to_s)
    x = fresh
    told("destroy_all", x.cars.destroy_all.to_s + " " + x.cars.size.to_s)
    x.cars.to_a
    late = Car.new(name: "late", train_id: x.id)
    Names.give(late.id, "C-late")
    late.save!
    told("kept until a reload", x.cars.to_a.size.to_s)
    x.reload
    told("after one", x.cars.to_a.size.to_s)
    x.cars.clear
    told("clear", x.cars.size.to_s)
  end

  def self.other_names
    yard = Yard.create!(name: "north")
    Names.give(yard.id, "Y1")
    wagon = yard.wagons.build(name: "a")
    Names.give(wagon.id, "W1")
    told("build", wagon.save.to_s)
    told("load", Yard.find(yard.id).wagons.map(&:name).join(" "))
    home = Wagon.find_by(name: "a").home
    told("back", home.nil? ? "none" : home.name.to_s)
    yard = Yard.find(yard.id)
    found = Wagon.find(wagon.id)
    yard.wagons.delete(found)
    told("delete an optional one", found.home_id.inspect + " " + yard.wagons.size.to_s)
  end
end

# == app/models/engine_steps.rb
class EngineSteps
  def self.told(title, text)
    puts "  " + title + ": " + text
  end

  def self.named(engine)
    engine.nil? ? "none" : engine.label
  end

  def self.fresh
    Train.find(Train.where(number: "1").first.id)
  end

  def self.loads
    t = Train.create!(number: "1")
    Names.give(t.id, "T1")
    x = fresh
    told("none", named(x.engine))
    told("again", named(x.engine) + " " + x.engine?.to_s + " " + x.has_engine?.to_s)
    e = x.build_engine(name: "a")
    Names.give(e.id, "E1")
    told("build", named(e) + " " + Names.of(e.train_id) + " " + e.save.to_s)
    x = fresh
    told("load", named(x.engine))
    told("again", named(x.engine))
    told("its owner", x.engine.train.label)
    owner = Engine.find_by(name: "a").train
    told("back and forth", owner.nil? ? "none" : named(owner.engine))
  end

  def self.assigns
    x = fresh
    e = x.create_engine(name: "b")
    Names.give(e.id, "E2")
    told("create over another", named(e) + " " + Engine.find_by(name: "a").train_id.inspect)
    c = Engine.new(name: "c")
    Names.give(c.id, "E3")
    x.engine = c
    told("assign a new one", named(x.engine))
    x.engine = c
    told("assign it again", named(x.engine))
    u = Train.new(number: "2")
    Names.give(u.id, "T2")
    d = Engine.new(name: "d")
    u.engine = d
    told("a new owner's", named(u.engine) + " " + u.save.to_s + " " + d.new_record?.to_s)
    u = Train.find(u.id)
    u.engine = Engine.find_by(name: "c")
    told("assign another's", named(u.engine) + " " + Names.of(Engine.find_by(name: "c").train_id))
    u.engine = nil
    told("assign nil", named(u.engine) + " " + Engine.find_by(name: "c").train_id.inspect)
    u = Train.find(u.id)
    first = Engine.new(name: "f", train: u)
    told("by the engine", named(u.engine))
    second = Engine.new(name: "g", train: u)
    told("by another", named(u.engine) + " " + Names.of(first.train_id) + " " + named(second))
  end
end

# == program
def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId then Names.of(value)
  else value.inspect
  end
end

puts "", "== belongs_to"
OwnerSteps.prepare
puts "", "== checking an owner"
OwnerSteps.checks
puts "", "== loading an owner"
OwnerSteps.loads
puts "", "== assigning an owner"
OwnerSteps.assigns
Car.all.each(&:delete)
Train.all.each(&:delete)
puts "", "== has_many"
ListSteps.prepare
puts "", "== reading a list"
ListSteps.reads
puts "", "== building"
ListSteps.builds
puts "", "== adding"
ListSteps.adds
puts "", "== a new owner"
ListSteps.new_owners
puts "", "== removing"
ListSteps.removes
puts "", "== other names"
ListSteps.other_names
Car.all.each(&:delete)
Train.all.each(&:delete)
puts "", "== has_one"
EngineSteps.loads
puts "", "== assigning an engine"
EngineSteps.assigns

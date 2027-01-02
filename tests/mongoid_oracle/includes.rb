# What Mongoid 9.1.1 sends and answers for `includes`: one query for each relation,
# and none when it is read.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/includes.rb > tests/mongoid_oracle/includes.expected
#
# tests/mongoid_includes_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_includes_#{Process.pid}"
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

puts "Recorded by includes.rb. Don't edit."

# == app/models/route.rb
class Route
  include Mongoid::Document
  field :name, type: String
  has_many :trains
end

# == app/models/train.rb
class Train
  include Mongoid::Document
  field :name, type: String
  belongs_to :route, optional: true
  has_many :cars
  has_many :signs
  has_one :engine

  scope :ready, -> { includes(:cars).order_by(name: :asc) }

  def self.whole
    includes(:cars, :engine)
  end
end

# == app/models/car.rb
class Car
  include Mongoid::Document
  field :name, type: String
  belongs_to :train, optional: true
  has_many :bolts
end

# == app/models/engine.rb
class Engine
  include Mongoid::Document
  field :name, type: String
  belongs_to :train, optional: true
end

# == app/models/bolt.rb
class Bolt
  include Mongoid::Document
  field :name, type: String
  belongs_to :car, optional: true
end

# == app/models/sign.rb
class Sign
  include Mongoid::Document
  field :name, type: String
  field :lit, type: Mongoid::Boolean, default: true
  belongs_to :train, optional: true
  default_scope -> { where(lit: true) }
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
    id.nil? ? "nobody" : all.fetch(id.to_s, "an id")
  end
end

# == app/models/includes_steps.rb
class IncludesSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.cars(train)
    train.name.to_s + "=" + train.cars.map { |car| car.name.to_s }.join(",")
  end

  def self.engine(train)
    found = train.engine
    train.name.to_s + "=" + (found.nil? ? "none" : found.name.to_s)
  end

  def self.owner(car)
    found = car.train
    car.name.to_s + "=" + (found.nil? ? "none" : found.name.to_s)
  end

  # Two with cars, one with none.
  def self.prepare
    north = Route.create!(name: "north")
    Names.give(north.id, "R-north")
    %w[a b c].each do |name|
      train = Train.create!(name: name, route: north)
      Names.give(train.id, "T-" + name)
      next if name == "c"
      %w[1 2].each do |number|
        car = Car.create!(name: name + number, train: train)
        Names.give(car.id, "C-" + name + number)
        bolt = Bolt.create!(name: name + number, car: car)
        Names.give(bolt.id, "B-" + name + number)
      end
      engine = Engine.create!(name: name, train: train)
      Names.give(engine.id, "E-" + name)
      sign = Sign.create!(name: name, train: train, lit: name == "a")
      Names.give(sign.id, "S-" + name)
    end
  end

  def self.many
    trains = Train.includes(:cars).to_a
    told("its cars", trains.map { |train| cars(train) }.join(" "))
    told("sizes", trains.map { |train| train.cars.size.to_s + train.cars.empty?.to_s }.join(" "))
    first = trains.first.cars.first
    told("its train", first.train.name.to_s + " " + first.train.equal?(trains.first).to_s)
    told("one of them", trains.first.cars.where(name: "a2").first.name.to_s)
    told("counted", trains.first.cars.count.to_s)
    told("without", Train.all.to_a.map { |train| cars(train) }.join(" "))
  end

  def self.belongs
    found = Car.includes(:train).to_a
    told("its train", found.map { |car| owner(car) }.join(" "))
    told("the same", found[0].train.equal?(found[1].train).to_s + " " + found[0].train.equal?(found[2].train).to_s)
    told("its cars", found[0].train.cars.map { |car| car.name.to_s }.join(" "))
    stray = Car.create!(name: "stray")
    Names.give(stray.id, "C-stray")
    gone = Train.create!(name: "gone")
    Names.give(gone.id, "T-gone")
    lost = Car.create!(name: "lost", train: gone)
    Names.give(lost.id, "C-lost")
    gone.delete
    told("with none", Car.includes(:train).where(:name.in => %w[a1 stray lost]).map { |car| owner(car) }.join(" "))
    told("no key at all", Car.includes(:train).where(name: "stray").map { |car| owner(car) }.join(" "))
    stray.delete
    lost.delete
  end

  def self.one
    told("its engine", Train.includes(:engine).map { |train| engine(train) }.join(" "))
    told("asked", Train.includes(:engine).map { |train| train.engine?.to_s }.join(" "))
    second = Engine.create!(name: "a again", train_id: Train.find_by(name: "a").id)
    Names.give(second.id, "E-again")
    told("of two", Train.includes(:engine).map { |train| engine(train) }.join(" "))
    second.delete
  end

  def self.several
    told("two", Train.includes(:cars, :engine).map { |train| cars(train) + engine(train) }.join(" "))
    told("a list", Train.includes([:engine, :cars]).map { |train| cars(train) + engine(train) }.join(" "))
    told("one by one", Train.includes(:engine).includes(:cars).map { |train| cars(train) + engine(train) }.join(" "))
    told("twice", Train.includes(:cars, :cars).includes(:cars).map { |train| cars(train) }.join(" "))
  end

  def self.nested
    routes = Route.includes(trains: :cars).to_a
    told("two deep", routes.map { |route| route.trains.map { |train| cars(train) }.join(" ") }.join(" "))
    routes = Route.includes(trains: [:cars, :engine]).to_a
    told("two of them", routes.map { |route| route.trains.map { |train| cars(train) + engine(train) }.join(" ") }.join(" "))
    found = Car.includes(train: :route).to_a
    told("up", found.map { |car| car.train.route.name.to_s }.join(" "))
    routes = Route.includes(trains: { cars: :bolts }).to_a
    told("three deep", routes.first.trains.first.cars.map { |car| car.bolts.map { |bolt| bolt.name.to_s }.join }.join(" "))
  end

  def self.queries
    told("where", Train.where(:name.in => %w[a c]).includes(:cars).map { |train| cars(train) }.join(" "))
    told("order and limit", Train.includes(:cars).order_by(name: :desc).skip(1).limit(1).map { |train| cars(train) }.join(" "))
    first = Train.includes(:cars).first
    told("first", cars(first))
    last = Train.includes(:cars).last
    told("last", cars(last))
    found = Train.includes(:cars).find(first.id)
    told("find", cars(found))
    by = Train.includes(:cars).find_by(name: "b")
    told("find_by", cars(by))
    told("none found", Train.where(name: "z").includes(:cars).to_a.size.to_s)
    told("first of none", Train.where(name: "z").includes(:cars).first.nil?.to_s)
    told("count", Train.includes(:cars).count.to_s)
    told("exists?", Train.includes(:cars).exists?.to_s)
    told("pluck", Train.includes(:cars).pluck(:name).join(" "))
  end

  def self.kept
    trains = Train.includes(:cars).order_by(name: :asc)
    trains.each { |train| told("each", cars(train)) }
    told("again", trains.map { |train| cars(train) }.join(" "))
  end

  def self.chained
    told("a scope", Train.ready.map { |train| cars(train) }.join(" "))
    told("a class method", Train.whole.map { |train| cars(train) + engine(train) }.join(" "))
    told("after one", Train.where(name: "a").whole.map { |train| cars(train) + engine(train) }.join(" "))
    north = Route.first
    told("of a has_many", north.trains.includes(:cars).map { |train| cars(train) }.join(" "))
    told("of some", north.trains.where(name: "b").includes(:cars).map { |train| cars(train) }.join(" "))
  end

  def self.scoped
    told("its signs", Train.includes(:signs).map { |train| train.name.to_s + "=" + train.signs.map { |sign| sign.name.to_s }.join }.join(" "))
  end

  def self.changes
    train = Train.includes(:cars).order_by(name: :asc).to_a.first
    extra = train.cars.create(name: "a3")
    Names.give(extra.id, "C-a3")
    told("one more", cars(train))
    train.cars.delete(extra)
    told("one less", cars(train))
    extra.delete
    train.reload
    told("reloaded", cars(train))
    car = Car.includes(:train).first
    car.train = nil
    told("taken off", owner(car) + " " + car.changed?.to_s)
  end

  def self.whole(name)
    Train.includes(:cars).where(name: name).first
  end

  def self.lists
    train = whole("a")
    built = train.cars.build(name: "a4")
    Names.give(built.id, "C-a4")
    told("with one built", train.cars.size.to_s + " " + cars(train))
    built.save
    told("saved", train.cars.size.to_s + " " + cars(train))
    told("any", train.cars.any?.to_s + " " + train.cars.first.name.to_s + " " + train.cars.last.name.to_s)
    told("exists?", train.cars.exists?.to_s)
    told("found", train.cars.find(built.id).name.to_s)
    told("deleted", train.cars.delete(built).name.to_s + " " + train.cars.size.to_s)
    built.delete
    bare = whole("c")
    told("of none", bare.cars.size.to_s + " " + bare.cars.first.nil?.to_s + " " + bare.cars.any?.to_s)
    added = bare.cars.create(name: "c1")
    Names.give(added.id, "C-c1")
    told("one added to none", bare.cars.size.to_s + " " + cars(bare))
    told("delete_all", bare.cars.delete_all.to_s)
    told("after it", bare.cars.size.to_s + " " + cars(bare))
  end

  def self.emptied
    train = whole("b")
    had = train.cars.to_a
    train.cars.clear
    told("clear", train.cars.size.to_s + " " + cars(train))
    train = whole("b")
    train.cars = had
    told("given", train.cars.size.to_s + " " + cars(train))
    train = whole("b")
    train.cars = [had.first]
    told("replaced", train.cars.size.to_s + " " + cars(train))
    told("destroy_all", train.cars.destroy_all.to_s)
    told("after it", train.cars.size.to_s + " " + cars(train))
  end

  def self.backs
    train = Train.includes(:engine).order_by(name: :asc).first
    told("its engine's train", train.engine.train.equal?(train).to_s)
    train.engine = nil
    told("without", engine(train))
    route = Route.includes(:trains).first
    told("its trains' route", route.trains.map { |one| one.route.equal?(route).to_s }.join(" "))
    found = Car.includes(:train).where(name: "a1").first
    told("its train's cars", found.train.cars.size.to_s + " " + cars(found.train))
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

IncludesSteps.prepare

puts "", "== a has_many"
IncludesSteps.many
puts "", "== a belongs_to"
IncludesSteps.belongs
puts "", "== a has_one"
IncludesSteps.one
puts "", "== several"
IncludesSteps.several
puts "", "== nested"
IncludesSteps.nested
puts "", "== of a query"
IncludesSteps.queries
puts "", "== used twice"
IncludesSteps.kept
puts "", "== in a chain"
IncludesSteps.chained
puts "", "== a default scope"
IncludesSteps.scoped
puts "", "== changed after"
IncludesSteps.changes
puts "", "== a list changed after"
IncludesSteps.lists
puts "", "== a list emptied after"
IncludesSteps.emptied
puts "", "== the other way"
IncludesSteps.backs

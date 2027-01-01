# What Mongoid 9.1.1 finds, counts, says and sends for the queries an app
# builds as it runs: scopes, and criteria kept in a variable. Needs the mongoid and actionpack gems and a MongoDB server,
# on which it makes a database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/chains.rb > tests/mongoid_oracle/chains.expected
#
# tests/mongoid_criteria_mongo_runtime.rs gives an app the files below and runs
# the program below them in it.
require "mongoid"
require "action_controller"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_chains_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints each query as it is sent.
class Sent
  def started(event)
    command = event.command
    case event.command_name
    when "find"
      said = "  find " + shown(command["filter"])
      said += " sort " + shown(command["sort"]) if command["sort"]
      said += " skip " + command["skip"].to_s if command["skip"]
      said += " limit " + command["limit"].to_s if command["limit"]
      said += " read " + command["projection"].keys.join(", ") if command["projection"]
      puts said
    when "aggregate" then puts "  count " + shown(command["pipeline"][0]["$match"])
    when "distinct" then puts "  distinct " + command["key"] + " " + shown(command["query"])
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

def insert(name, document)
  Mongoid.default_client[name].insert_one(document)
end

# What a controller's `params[:given]` is.
def given(value)
  ActionController::Parameters.new(given: value)[:given]
end

puts "Recorded by chains.rb. Don't edit."

# == app/models/barge.rb
class Barge
  include Mongoid::Document
  field :name, type: String
  field :tons, type: Integer
  field :rank, type: Integer
  field :rt, as: :rate, type: Float
  field :sealed, type: Mongoid::Boolean
  field :due, type: Time
  field :tags, type: Array

  scope :heavy, -> { where(:tons.gt => 10) }
  scope :over, ->(tons) { where(:tons.gt => tons) }
  scope :under, ->(tons) { where(:tons.lt => tons) }
  scope :named, ->(name) { where(name: name) if name.present? }
  scope :ranked, -> { order(rank: :asc) }
  scope :heaviest, -> { heavy.order(tons: :desc) }

  def self.sealed_ones
    where(sealed: true)
  end

  def self.top(count)
    ranked.limit(count)
  end

  def self.sealed_count
    where(sealed: true).count
  end

  def self.sealed_first
    Barge.where(sealed: true).first.name
  end
end

# == app/models/lighter.rb
class Lighter
  include Mongoid::Document
  field :name, type: String
  field :sunk, type: Mongoid::Boolean, default: false
  field :rank, type: Integer
  default_scope -> { where(sunk: false).order(rank: :asc) }
  scope :called, ->(name) { where(name: name) }
end

# == app/services/chains.rb
class Chains
  def self.names(found)
    found.map { |barge| barge.name }
  end

  def self.scope = names(Barge.heavy)
  def self.with_an_argument = names(Barge.over(5).ranked)
  def self.of_scopes = names(Barge.heavy.ranked)
  def self.of_a_scope = names(Barge.heaviest)
  def self.then_where = names(Barge.heavy.where(sealed: true))
  def self.after_where = names(Barge.where(sealed: true).heavy)
  def self.on_one_field = names(Barge.heavy.over(20))
  def self.between = names(Barge.heavy.under(28))
  def self.between_and_more = names(Barge.heavy.under(28).over(20).named("d"))
  def self.operator_and_value = names(Barge.heavy.where(tons: 25))
  def self.equal_twice = names(Barge.named("a").named("b"))
  def self.equal_three_times = names(Barge.named("a").named("b").named("c"))
  def self.nothing_asked = names(Barge.named(nil).ranked)
  def self.class_method = names(Barge.sealed_ones.ranked)
  def self.class_method_last = names(Barge.ranked.sealed_ones)
  def self.limited(count) = names(Barge.top(count))
  def self.counting = [Barge.sealed_count, Barge.heavy.sealed_count]
  def self.naming_itself = Barge.heavy.ranked.sealed_first

  def self.count = Barge.heavy.count
  def self.size = Barge.heavy.size
  def self.length = Barge.heavy.length
  def self.count_of_a_page = Barge.ranked.skip(1).limit(2).count
  def self.exists = Barge.heavy.exists?
  def self.any = Barge.heavy.any?
  def self.empty = Barge.over(1000).empty?
  def self.first = Barge.heavy.ranked.first.name
  def self.first_of_none = Barge.over(1000).first.nil?
  def self.first_two = names(Barge.heavy.ranked.first(2))
  def self.last = Barge.heavy.ranked.last.name
  def self.find(id) = Barge.heavy.find(id).name
  def self.find_by(name) = Barge.heavy.find_by(name: name).name
  def self.pluck = Barge.heavy.ranked.pluck(:name)
  def self.pluck_two = Barge.heavy.ranked.pluck(:name, :tons)
  def self.distinct = Barge.heavy.distinct(:sealed)
  def self.to_a = names(Barge.heavy.ranked.to_a)

  def self.forked
    base = Barge.heavy
    sealed = base.where(sealed: true)
    open = base.where(sealed: false)
    [names(base), names(sealed), names(open)]
  end

  def self.narrowed_apart
    base = Barge.heavy
    light = base.under(28)
    [names(light), names(base)]
  end

  def self.loaded
    base = Barge.heavy.ranked
    [names(base), names(base), base.count, base.size, base.first.name, base.to_a.length]
  end
end

# == app/services/search.rb
class Search
  def self.run(name, least, sealed, sort, page, per)
    found = Barge.all
    found = found.where(name: name) if name.present?
    found = found.where(:tons.gte => least) if least.present?
    found = found.where(sealed: sealed) unless sealed.nil?
    found = sort == "name" ? found.order(name: :asc) : found.order(rank: :desc)
    found = found.skip((page - 1) * per).limit(per)
    found.map { |barge| barge.name }
  end

  def self.page(limit, skip)
    Barge.ranked.skip(skip).limit(limit).map { |barge| barge.name }
  end

  def self.by(filter)
    Barge.ranked.where(filter).map { |barge| barge.name }
  end
end

# == app/services/defaults.rb
class Defaults
  def self.names(found)
    found.map { |lighter| lighter.name }
  end

  def self.all = names(Lighter.all)
  def self.where = names(Lighter.where(name: "a"))
  def self.scope = names(Lighter.called("b"))
  def self.reordered = names(Lighter.order(name: :desc))
  def self.contrary = names(Lighter.where(sunk: true))
  def self.contrary_twice = names(Lighter.where(sunk: true).where(sunk: false))
  def self.count = Lighter.count
  def self.first = Lighter.first.name
  def self.exists = Lighter.where(name: "c").exists?
  def self.find(id) = Lighter.find(id).name
  def self.fresh = Lighter.new(name: "z").sunk
end

# == program
def id(number)
  BSON::ObjectId.from_string(number.to_s.rjust(24, "0"))
end

def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId then "id " + value.to_s
  when Time then "time " + value.getutc.strftime("%Y-%m-%dT%H:%M:%S")
  else value.inspect
  end
end

insert("barges", { "_id" => id(1), "name" => "a", "tons" => 12, "rank" => 3, "rt" => 1.5, "sealed" => true })
insert("barges", { "_id" => id(2), "name" => "b", "tons" => 4, "rank" => 1, "rt" => 2.5, "sealed" => true })
insert("barges", { "_id" => id(3), "name" => "c", "tons" => 30, "rank" => 2, "rt" => 0.5, "sealed" => false })
insert("barges", { "_id" => id(4), "name" => "d", "tons" => 25, "rank" => 4, "sealed" => true })
insert("lighters", { "_id" => id(1), "name" => "a", "sunk" => false, "rank" => 2 })
insert("lighters", { "_id" => id(2), "name" => "b", "sunk" => false, "rank" => 1 })
insert("lighters", { "_id" => id(3), "name" => "c", "sunk" => true, "rank" => 3 })

def asked(what)
  puts what + ": " + yield.inspect
rescue StandardError => e
  puts what + ": raises " + e.class.name.to_s
end

puts "", "== scopes"
asked("a scope") { Chains.scope }
asked("with an argument") { Chains.with_an_argument }
asked("of scopes") { Chains.of_scopes }
asked("of a scope") { Chains.of_a_scope }
asked("then where") { Chains.then_where }
asked("after where") { Chains.after_where }
asked("on one field") { Chains.on_one_field }
asked("between") { Chains.between }
asked("between and more") { Chains.between_and_more }
asked("operator and value") { Chains.operator_and_value }
asked("equal twice") { Chains.equal_twice }
asked("equal three times") { Chains.equal_three_times }
asked("nothing asked") { Chains.nothing_asked }
asked("a class method") { Chains.class_method }
asked("a class method last") { Chains.class_method_last }
asked("limited") { Chains.limited(2) }
asked("counting") { Chains.counting }
asked("naming itself") { Chains.naming_itself }

puts "", "== what a scope answers"
asked("count") { Chains.count }
asked("size") { Chains.size }
asked("length") { Chains.length }
asked("count of a page") { Chains.count_of_a_page }
asked("exists?") { Chains.exists }
asked("any?") { Chains.any }
asked("empty?") { Chains.empty }
asked("first") { Chains.first }
asked("first of none") { Chains.first_of_none }
asked("first two") { Chains.first_two }
asked("last") { Chains.last }
asked("find") { Chains.find("000000000000000000000001") }
asked("find outside it") { Chains.find("000000000000000000000002") }
asked("find_by") { Chains.find_by("c") }
asked("find_by outside it") { Chains.find_by("b") }
asked("pluck") { Chains.pluck }
asked("pluck two") { Chains.pluck_two }
asked("distinct") { Chains.distinct }
asked("to_a") { Chains.to_a }

puts "", "== kept in a variable"
asked("forked") { Chains.forked }
asked("narrowed apart") { Chains.narrowed_apart }
asked("loaded") { Chains.loaded }

puts "", "== a search"
asked("nothing given") { Search.run(nil, nil, nil, nil, 1, 10) }
asked("a name") { Search.run(given("a"), nil, nil, nil, 1, 10) }
asked("blank") { Search.run(given(""), given(""), nil, nil, 1, 10) }
asked("all given") { Search.run(given("d"), given("5"), true, "name", 1, 10) }
asked("a second page") { Search.run(nil, nil, nil, "name", 2, 3) }
asked("an operator") { Search.run(given({ "$ne" => "x" }), nil, nil, nil, 1, 10) }

puts "", "== a page's size"
asked("numbers") { Search.page(2, 1) }
asked("text") { Search.page(given("2"), given("1")) }
asked("nil") { Search.page(nil, nil) }
asked("zero") { Search.page(0, 0) }
asked("no number") { Search.page(given("x"), given("")) }

puts "", "== conditions in a variable"
asked("of Symbols") { Search.by({ name: "a" }) }
asked("of Strings") { Search.by({ "tons" => "4" }) }
asked("an alias") { Search.by({ rate: "0.5" }) }
asked("none") { Search.by({}) }
asked("nil") { Search.by(nil) }
asked("a request's") { Search.by(given({ "name" => "a" })) }

puts "", "== a default scope"
asked("all") { Defaults.all }
asked("where") { Defaults.where }
asked("a scope") { Defaults.scope }
asked("reordered") { Defaults.reordered }
asked("contrary") { Defaults.contrary }
asked("contrary twice") { Defaults.contrary_twice }
asked("count") { Defaults.count }
asked("first") { Defaults.first }
asked("exists?") { Defaults.exists }
asked("find") { Defaults.find("000000000000000000000001") }
asked("find outside it") { Defaults.find("000000000000000000000003") }
asked("fresh") { Defaults.fresh }

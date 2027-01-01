# What Mongoid 9.1.1 finds, counts, says and sends for each query that
# Roundhouse runs. Needs the mongoid and actionpack gems and a MongoDB server,
# on which it makes a database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/queries.rb > tests/mongoid_oracle/queries.expected
#
# tests/mongoid_queries_mongo_runtime.rs gives an app the files below and runs
# the program below them in it.
require "mongoid"
require "action_controller"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_queries_#{Process.pid}"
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

puts "Recorded by queries.rb. Don't edit."

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  field :name, type: String
  field :tons, type: Integer
  field :rank, type: Integer
  field :rt, as: :rate, type: Float
  field :price, type: BigDecimal
  field :sealed, type: Mongoid::Boolean
  field :due, type: Time
  field :stamp, type: DateTime
  field :day, type: Date
  field :owner, type: BSON::ObjectId
  field :tags, type: Array
  field :extra, type: Hash
end

# == app/services/said.rb
class Said
  def self.say(what, found)
    puts what + ": " + found.inspect
  end

  def self.names(crates)
    crates.map { |crate| crate.name }
  end

  def self.name_of(crate)
    crate.nil? ? "none" : crate.name.to_s
  end

  def self.raised(what)
    yield
    puts what + ": raises nothing"
  rescue StandardError => e
    puts what + ": raises " + e.class.name.to_s, e.message.to_s
  end
end

# == app/services/where_queries.rb
class WhereQueries
  ID = "000000000000000000000001"

  def self.run(given)
    Said.say "a name", Said.names(Crate.where(name: "a"))
    Said.say "by a String key", Said.names(Crate.where("name" => "a"))
    Said.say "a Symbol for text", Said.names(Crate.where(name: :a))
    Said.say "two fields", Said.names(Crate.where(tons: 10, rank: 5))
    Said.say "two calls", Said.names(Crate.where(tons: 10).where(rank: 5))
    Said.say "one field twice", Said.names(Crate.where(tons: 10).where(tons: 20))
    Said.say "one field three times", Said.names(Crate.where(tons: 10).where(tons: 20).where(name: "a").where(tons: 30))
    Said.say "nil", Said.names(Crate.where(tons: nil))
    Said.say "text for a number", Said.names(Crate.where(tons: "10"))
    Said.say "text that is none", Said.names(Crate.where(tons: "abc"))
    Said.say "blank for a number", Said.names(Crate.where(tons: ""))
    Said.say "a number with a part", Said.names(Crate.where(tons: 10.5))
    Said.say "a whole Float", Said.names(Crate.where(tons: 10.0))
    Said.say "a Float", Said.names(Crate.where(rate: 1.5))
    Said.say "a whole number for a Float", Said.names(Crate.where(rate: 2))
    Said.say "by the stored name", Said.names(Crate.where(rt: 1.5))
    Said.say "a number for text", Said.names(Crate.where(name: 1))
    Said.say "true", Said.names(Crate.where(sealed: true))
    Said.say "text for true", Said.names(Crate.where(sealed: "1"))
    Said.say "false", Said.names(Crate.where(sealed: false))
    Said.say "an id's text", Said.names(Crate.where(id: ID))
    Said.say "_id", Said.names(Crate.where(_id: given))
    Said.say "text that is no id", Said.names(Crate.where(id: "nope"))
    Said.say "no id", Said.names(Crate.where(id: nil))
    Said.say "another's id", Said.names(Crate.where(owner: ID))
    Said.say "a list", Said.names(Crate.where(tons: [10, 20]))
    Said.say "a list of ids", Said.names(Crate.where(id: [ID]))
    Said.say "one of a list", Said.names(Crate.where(tags: "bulk"))
    Said.say "a whole list", Said.names(Crate.where(tags: ["dry", "bulk"]))
    Said.say "in another order", Said.names(Crate.where(tags: ["bulk", "dry"]))
    Said.say "an empty list", Said.names(Crate.where(tags: []))
    Said.say "a list with a number", Said.names(Crate.where(tags: ["a", 1, nil, 1.5]))
    Said.say "a whole Hash", Said.names(Crate.where(extra: { "a" => 1, "b" => [1] }))
    Said.say "a Time", Said.names(Crate.where(due: Time.utc(2026, 1, 2, 3, 4, 5)))
    Said.say "a Time's text", Said.names(Crate.where(due: "2026-01-02 03:04:05"))
    Said.say "a Date", Said.names(Crate.where(day: Date.new(2026, 1, 2)))
    Said.say "a Date's text", Said.names(Crate.where(day: "2026-01-02"))
    Said.say "a DateTime", Said.names(Crate.where(stamp: DateTime.new(2026, 1, 2, 3, 4, 5)))
    Said.say "a decimal", Said.names(Crate.where(price: BigDecimal("1.50")))
    Said.say "a decimal's text", Said.names(Crate.where(price: "1.5"))
    Said.say "nothing like it", Said.names(Crate.where(name: "z"))
    crate = Crate.where(name: "c").to_a[0]
    Said.say "a record found", [crate.id.to_s, crate.tons, crate.rate, crate.tags, crate.persisted?, crate.changed?]
  end
end

# == app/services/operator_queries.rb
class OperatorQueries
  def self.run
    Said.say ":tons.gt", Said.names(Crate.where(:tons.gt => 10))
    Said.say ":tons.gte", Said.names(Crate.where(:tons.gte => 20))
    Said.say ":tons.lt", Said.names(Crate.where(:tons.lt => 20))
    Said.say ":tons.lte", Said.names(Crate.where(:tons.lte => 20))
    Said.say ":tons.ne", Said.names(Crate.where(:tons.ne => 10))
    Said.say ":tons.ne nil", Said.names(Crate.where(:tons.ne => nil))
    Said.say ":tons.gt nil", Said.names(Crate.where(:tons.gt => nil))
    Said.say ":tons.gt text", Said.names(Crate.where(:tons.gt => "10"))
    Said.say "$gt", Said.names(Crate.where(tons: { "$gt" => 10 }))
    Said.say "$gte and $lt", Said.names(Crate.where(tons: { "$gte" => 10, "$lt" => 30 }))
    Said.say "gt", Said.names(Crate.gt(tons: 10))
    Said.say "gte", Said.names(Crate.gte(tons: 20))
    Said.say "lt", Said.names(Crate.lt(tons: 20))
    Said.say "lte", Said.names(Crate.lte(tons: 20))
    Said.say "ne", Said.names(Crate.ne(tons: 10))
    Said.say "gt and lt, chained", Said.names(Crate.gt(tons: 10).lt(tons: 30))
    Said.say "gt twice", Said.names(Crate.gt(tons: 10).gt(tons: 20))
    Said.say "gt and an equality", Said.names(Crate.gt(tons: 5).where(tons: 10))
    Said.say "gt of a time", Said.names(Crate.where(:due.gt => Time.utc(2026, 1, 1)))
    Said.say "lte of a day", Said.names(Crate.where(:day.lte => Date.new(2026, 1, 2)))
  end
end

# == app/services/list_queries.rb
class ListQueries
  def self.run
    Said.say ":tons.in", Said.names(Crate.where(:tons.in => [10, 30]))
    Said.say ":tons.in text", Said.names(Crate.where(:tons.in => ["10", 30]))
    Said.say ":tons.in nil", Said.names(Crate.where(:tons.in => [nil, 20]))
    Said.say ":tons.in nothing", Said.names(Crate.where(:tons.in => []))
    Said.say ":tons.nin", Said.names(Crate.where(:tons.nin => [10]))
    Said.say ":tons.nin nil", Said.names(Crate.where(:tons.nin => [nil, 20]))
    Said.say ":tons.nin nothing", Said.names(Crate.where(:tons.nin => []))
    Said.say "$in", Said.names(Crate.where(name: { "$in" => ["a", "b"] }))
    Said.say "$nin", Said.names(Crate.where(name: { "$nin" => ["a", "b"] }))
    Said.say "in", Said.names(Crate.in(name: ["a", "b"]))
    Said.say "in one", Said.names(Crate.in(tons: 10))
    Said.say "in nil", Said.names(Crate.in(tons: nil))
    Said.say "any_in", Said.names(Crate.any_in(name: ["a", "b"]))
    Said.say "nin", Said.names(Crate.nin(name: ["a", "b"]))
    Said.say "nin one", Said.names(Crate.nin(name: "a"))
    Said.say "in twice", Said.names(Crate.in(tons: [10]).in(tons: [10, 20]))
    Said.say "in and nin", Said.names(Crate.in(tons: [10, 20]).nin(tons: [20]))
    Said.say "ids in", Said.names(Crate.in(id: ["000000000000000000000001", "nope"]))
    Said.say "tags in", Said.names(Crate.in(tags: ["dry", "none"]))
    held(["10", 20], "a", [1, nil])
  end

  # Lists the program has made.
  def self.held(tons, name, numbers)
    Said.say ":tons.in a variable", Said.names(Crate.where(:tons.in => tons))
    Said.say "in a variable", Said.names(Crate.in(tons: tons))
    Said.say "nin a variable", Said.names(Crate.nin(tons: tons))
    Said.say "in one variable", Said.names(Crate.in(name: name))
    Said.say "in a list of variables", Said.names(Crate.in(name: [name, "b"]))
    Said.say "in other values", Said.names(Crate.in(name: numbers))
    none = nil
    Said.say "in a nil variable", Said.names(Crate.in(tons: none))
  end
end

# == app/services/order_queries.rb
class OrderQueries
  def self.run
    Said.say "order(rank: 1)", Said.names(Crate.order(rank: 1))
    Said.say "order(rank: :desc)", Said.names(Crate.order(rank: :desc))
    Said.say "order(\"rank desc\")", Said.names(Crate.order("rank desc"))
    Said.say "order_by(tons: 1, name: -1)", Said.names(Crate.order_by(tons: 1, name: -1))
    Said.say "order, twice", Said.names(Crate.order(tons: 1).order(id: -1))
    Said.say "order by a stored name", Said.names(Crate.order(rate: 1, id: 1))
    Said.say "one field twice", Said.names(Crate.order(rank: 1).order(tons: 1).order(rank: -1))
    Said.say "where and order", Said.names(Crate.where(tons: 10).order(rank: -1))
  end
end

# == app/services/page_queries.rb
class PageQueries
  def self.run
    Said.say "limit", Said.names(Crate.order(id: 1).limit(2))
    Said.say "skip", Said.names(Crate.order(id: 1).skip(4))
    Said.say "offset", Said.names(Crate.order(id: 1).offset(4))
    Said.say "skip and limit", Said.names(Crate.order(id: 1).skip(1).limit(2))
    Said.say "skip past the last", Said.names(Crate.order(id: 1).skip(10))
    Said.say "limit, twice", Said.names(Crate.order(id: 1).limit(5).limit(1))
    Said.say "where, order, skip and limit", Said.names(Crate.where(:tons.ne => nil).order(name: -1).skip(1).limit(2))
  end
end

# == app/services/first_queries.rb
class FirstQueries
  def self.run
    Said.say "first", Said.name_of(Crate.first)
    Said.say "where.first", Said.name_of(Crate.where(tons: 10).first)
    Said.say "where.first of none", Said.name_of(Crate.where(name: "z").first)
    Said.say "order.first", Said.name_of(Crate.order(rank: 1).first)
    Said.say "skip.first", Said.name_of(Crate.skip(1).first)
    Said.say "limit.first", Said.name_of(Crate.limit(2).first)
    Said.say "first(2)", Said.names(Crate.first(2))
    Said.say "order.first(2)", Said.names(Crate.order(rank: :desc).first(2))
    Said.say "limit(2).first(3)", Said.names(Crate.limit(2).first(3))
    Said.say "where.first(2) of none", Said.names(Crate.where(name: "z").first(2))
  end
end

# == app/services/last_queries.rb
class LastQueries
  def self.run
    Said.say "last", Said.name_of(Crate.last)
    Said.say "where.last", Said.name_of(Crate.where(tons: 10).last)
    Said.say "where.last of none", Said.name_of(Crate.where(name: "z").last)
    Said.say "order.last", Said.name_of(Crate.order(rank: 1).last)
    Said.say "order by two.last", Said.name_of(Crate.order(tons: 1, rank: -1).last)
    Said.say "skip.last", Said.name_of(Crate.skip(1).last)
    Said.say "limit.last", Said.name_of(Crate.limit(2).last)
    Said.say "last(2)", Said.names(Crate.last(2))
    Said.say "order.last(2)", Said.names(Crate.order(rank: :desc).last(2))
    Said.say "skip.last(2)", Said.names(Crate.order(id: 1).skip(1).last(2))
  end
end

# == app/services/count_queries.rb
class CountQueries
  def self.run
    Said.say "count", Crate.count
    Said.say "where.count", Crate.where(tons: 10).count
    Said.say "where.count of none", Crate.where(name: "z").count
    Said.say "limit.count", Crate.limit(2).count
    Said.say "skip.count", Crate.skip(2).count
    Said.say "order.count", Crate.order(rank: 1).count
    Said.say "where.size", Crate.where(tons: 10).size
    Said.say "limit.length", Crate.limit(2).length
  end
end

# == app/services/exists_queries.rb
class ExistsQueries
  ID = "000000000000000000000001"

  def self.run(given)
    Said.say "exists?", Crate.exists?
    Said.say "where.exists?", Crate.where(tons: 10).exists?
    Said.say "where.exists? of none", Crate.where(name: "z").exists?
    Said.say "skip(5).exists?", Crate.skip(5).exists?
    Said.say "skip(6).exists?", Crate.skip(6).exists?
    Said.say "limit.exists?", Crate.limit(1).exists?
    Said.say "order.exists?", Crate.order(rank: 1).exists?
    Said.say "exists?(an id's text)", Crate.exists?(ID)
    Said.say "exists?(text that is no id)", Crate.exists?("nope")
    Said.say "exists?(name: \"c\")", Crate.exists?(name: "c")
    Said.say "where.exists?(name: \"c\")", Crate.where(tons: 10).exists?(name: "c")
    by_id(given, nil)
  end

  def self.by_id(id, none)
    Said.say "exists?(an id)", Crate.exists?(id)
    Said.say "exists?(a nil variable)", Crate.exists?(none)
  end
end

# == app/services/find_queries.rb
class FindQueries
  ID = "000000000000000000000001"

  def self.run
    Said.say "find", Said.name_of(Crate.find(ID))
    Said.say "where.find", Said.name_of(Crate.where(tons: 10).find(ID))
    Said.say "order.find", Said.name_of(Crate.order(rank: 1).find(ID))
    Said.raised("where.find of another") { Crate.where(tons: 20).find(ID) }
    Said.raised("where.find of no id") { Crate.where(tons: 20).find("nope") }
    missing(nil)
  end

  def self.missing(id)
    Said.raised("where.find of nil") { Crate.where(tons: 20).find(id) }
  end
end

# == app/services/find_by_queries.rb
class FindByQueries
  def self.run
    Said.say "find_by", Crate.find_by(name: "b").name
    Said.say "find_by!", Crate.find_by!(name: "b").name
    Said.say "two fields", Crate.find_by(tons: 10, rank: 5).name
    Said.say "text for a number", Crate.find_by(tons: "20").name
    Said.say "an operator", Crate.find_by(:tons.gt => 20).name
    Said.say "where.find_by", Crate.where(tons: 10).find_by(name: "f").name
    Said.say "order.find_by", Crate.order(rank: 1).find_by(tons: 10).name
    Said.say "skip.find_by", Crate.order(id: 1).skip(1).find_by(tons: 10).name
    Said.say "by a stored name", Crate.find_by(rt: 1.5).name
    Said.raised("none") { Crate.find_by(name: "z") }
    Said.raised("none, by text for a number") { Crate.find_by(tons: "11", name: nil) }
    Said.raised("none, under a where") { Crate.where(tons: 10).find_by(name: "b") }
    held("z", 11)
  end

  def self.held(name, tons)
    Said.raised("none, by variables") { Crate.find_by(name: name, "tons" => tons) }
  end
end

# == app/services/pluck_queries.rb
class PluckQueries
  def self.run
    Said.say "pluck(:name)", Crate.order(id: 1).pluck(:name)
    Said.say "pluck(:tons)", Crate.order(id: 1).pluck(:tons)
    Said.say "pluck(:rate)", Crate.order(id: 1).pluck(:rate)
    Said.say "pluck(:rt)", Crate.order(id: 1).pluck(:rt)
    Said.say "pluck(:sealed)", Crate.order(id: 1).pluck(:sealed)
    Said.say "pluck(:tags)", Crate.order(id: 1).pluck(:tags)
    Said.say "pluck(:id)", Crate.order(id: 1).limit(2).pluck(:id).map { |id| id.to_s }
    Said.say "pluck(:price)", Crate.order(id: 1).limit(2).pluck(:price).map { |price| price.nil? ? "nil" : price.to_s("F") }
    Said.say "pluck(:day)", Crate.order(id: 1).limit(2).pluck(:day).map { |day| day.nil? ? "nil" : day.iso8601 }
    Said.say "pluck(:due)", Crate.order(id: 1).limit(2).pluck(:due).map { |due| due.nil? ? "nil" : due.getutc.iso8601 }
    Said.say "pluck(:name, :rate)", Crate.order(id: 1).pluck(:name, :rate)
    Said.say "pluck, skip and limit", Crate.order(id: 1).skip(2).limit(2).pluck(:tons)
    Said.say "where.pluck of none", Crate.where(name: "z").pluck(:name)
    Said.say "pluck on the class", Crate.pluck(:name).sort
    Said.say "a value of another type", Crate.where(name: "g").pluck(:tons)
  end
end

# == app/services/distinct_queries.rb
class DistinctQueries
  def self.run
    Said.say "distinct(:name)", Crate.distinct(:name).sort
    Said.say "distinct(:rank)", Crate.distinct(:rank).sort
    Said.say "distinct(:tons)", Crate.distinct(:tons).map { |tons| tons.to_s }.sort
    Said.say "distinct(:rate)", Crate.distinct(:rate).map { |rate| rate.to_s }.sort
    Said.say "where.distinct", Crate.where(tons: 10).distinct(:name).sort
    Said.say "limit.distinct", Crate.limit(2).distinct(:rank).sort
    Said.say "distinct(:tags)", Crate.distinct(:tags).map { |tag| tag.inspect }.sort
    Said.say "distinct(:id)", Crate.distinct(:id).map { |id| id.to_s }.sort
  end
end

# == app/services/list_answers.rb
# What a query answers to beside its documents.
class ListAnswers
  def self.run
    Said.say "empty?", Crate.where(name: "a").empty?
    Said.say "empty? of none", Crate.where(name: "z").empty?
    Said.say "any?", Crate.where(name: "a").any?
    Said.say "present?", Crate.where(name: "z").present?
    Said.say "to_a", Crate.where(name: "a").to_a.length
    Said.say "each_with_index", Crate.order(id: 1).limit(2).each_with_index.map { |crate, i| crate.name.to_s + i.to_s }
    Said.say "select with a block", Said.names(Crate.order(id: 1).select { |crate| crate.tons == 10 })
    Said.say "sum with a block", Crate.where(tons: 10).sum { |crate| crate.tons }
    Said.say "each", walked
  end

  def self.walked
    found = []
    Crate.where(:tons.gt => 10).order(name: 1).each do |crate|
      found << crate.name
    end
    found
  end
end

# == app/services/cast_queries.rb
# What each type of field makes of a value it is asked for.
class CastQueries
  def self.by_text(given)
    Crate.where(name: given).to_a.length
  end

  def self.by_integer(given)
    Crate.where(tons: given).to_a.length
  end

  def self.by_float(given)
    Crate.where(rate: given).to_a.length
  end

  def self.by_decimal(given)
    Crate.where(price: given).to_a.length
  end

  def self.by_boolean(given)
    Crate.where(sealed: given).to_a.length
  end

  def self.by_time(given)
    Crate.where(due: given).to_a.length
  end

  def self.by_datetime(given)
    Crate.where(stamp: given).to_a.length
  end

  def self.by_date(given)
    Crate.where(day: given).to_a.length
  end

  def self.by_id(given)
    Crate.where(id: given).to_a.length
  end

  def self.by_list(given)
    Crate.where(tags: given).to_a.length
  end

  def self.by_hash(given)
    Crate.where(extra: given).to_a.length
  end
end

# == app/services/request_queries.rb
# Queries of what a request sends.
class RequestQueries
  def self.by_name(given)
    Said.names(Crate.where(name: given))
  end

  def self.by_tons(given)
    Said.names(Crate.where(:tons.gt => given))
  end

  def self.by_tag(given)
    Said.names(Crate.where(tags: given))
  end

  def self.by_extra(given)
    Said.names(Crate.where(extra: given))
  end

  def self.by_names(given)
    Said.names(Crate.in(name: given))
  end

  def self.found(given)
    Crate.find_by(name: given).name
  end

  def self.named?(given)
    Crate.exists?(name: given)
  end

  def self.there?(given)
    Crate.exists?(given)
  end
end

# == program
def shown(value)
  case value
  when DateTime then shown(value.to_time)
  when Date then shown(Time.utc(value.year, value.month, value.day))
  when Time then "time " + value.getutc.strftime("%Y-%m-%dT%H:%M:%S.%3NZ")
  when BSON::ObjectId then "id " + value.to_s
  when BSON::Decimal128 then "decimal " + value.to_s
  when BigDecimal then "decimal " + BSON::Decimal128.new(value).to_s
  when Array then "[" + value.map { |item| shown(item) }.join(", ") + "]"
  when Hash then "{" + value.map { |key, item| key.to_s + ": " + shown(item) }.join(", ") + "}"
  when Symbol then "symbol " + value.inspect
  else value.inspect
  end
end

def id(number)
  BSON::ObjectId.from_string(number.to_s.rjust(24, "0"))
end

insert("crates", { "_id" => id(1), "name" => "a", "tons" => 10, "rank" => 5, "rt" => 1.5, "price" => BSON::Decimal128.new("1.50"), "sealed" => true, "due" => Time.utc(2026, 1, 2, 3, 4, 5), "stamp" => Time.utc(2026, 1, 2, 3, 4, 5), "day" => Time.utc(2026, 1, 2), "owner" => id(1), "tags" => ["bulk"], "extra" => { "a" => 1, "b" => [1] } })
insert("crates", { "_id" => id(2), "name" => "b", "rank" => 4, "sealed" => false })
insert("crates", { "_id" => id(3), "name" => "c", "tons" => 30, "rank" => 1, "rt" => 2.0, "tags" => ["dry", "bulk"] })
insert("crates", { "_id" => id(4), "name" => "d", "tons" => nil, "rank" => 2, "rt" => nil, "tags" => [] })
insert("crates", { "_id" => id(5), "name" => "e", "tons" => 20, "rank" => 3, "day" => Time.utc(2026, 1, 3) })
insert("crates", { "_id" => id(6), "name" => "f", "tons" => 10, "tags" => ["bulk", ["dry", "bulk"]] })

puts "", "== where"
WhereQueries.run(id(1))
puts "", "== operators"
OperatorQueries.run
puts "", "== in and nin"
ListQueries.run
puts "", "== order"
OrderQueries.run
puts "", "== skip and limit"
PageQueries.run
puts "", "== first"
FirstQueries.run
puts "", "== last"
LastQueries.run
puts "", "== count"
CountQueries.run
puts "", "== exists?"
ExistsQueries.run(id(1))
puts "", "== find"
FindQueries.run
puts "", "== find_by"
FindByQueries.run
puts "", "== pluck"
insert("crates", { "_id" => id(7), "name" => "g", "tons" => "70" })
PluckQueries.run
puts "", "== distinct"
DistinctQueries.run
puts "", "== what a list answers"
ListAnswers.run

def casted(what)
  puts what
  puts "   " + yield.to_s
rescue StandardError => e
  puts "   raises " + e.class.name.to_s
end

# A time's text has no day or no year in the last four, which are then today's.
def each_cast(given, moments = false)
  [
    ["nil", nil], ["text", "abc"], ["blank", ""], ["a space", " "], ["\"1.0\"", "1.0"], ["\"1.5\"", "1.5"],
    ["\"1e3\"", "1e3"], ["\"0x1f\"", "0x1f"], ["\"1_000\"", "1_000"], ["\"-3\"", "-3"], ["\"true\"", "true"], ["\"no\"", "no"],
    ["1", 1], ["0", 0], ["1.0", 1.0], ["1.5", 1.5], ["a decimal", BigDecimal("2.50")], ["a round decimal", BigDecimal("100")], ["true", true], ["false", false],
    ["a Time", Time.utc(2026, 1, 2, 3, 4, 5)], ["a Time in a zone", Time.new(2026, 1, 2, 23, 0, 0, "-05:00")], ["a Date", Date.new(2026, 1, 2)], ["a DateTime", DateTime.new(2026, 1, 2, 23, 0, 0, "-05:00")],
    ["a day's text", "2026-01-02"], ["a time's text", "2026-01-02 03:04:05"], ["a time's text in a zone", "2026-01-02T23:00:00-05:00"],
    ["an id", id(1)], ["an id's text", "000000000000000000000001"], ["a list", ["1", 2, nil]], ["a list in a list", ["1", ["2"]]], ["an empty list", []], ["\"12\"", "12"], ["\" 12 \"", " 12 "], ["\"12.\"", "12."], ["\"010\"", "010"],
  ].each_with_index { |(what, value), i| casted(" " + what) { given.call(value) } unless moments && i >= 32 }
end

puts "", "== casts to String"
each_cast(->(value) { CastQueries.by_text(value) })
puts "", "== casts to Integer"
each_cast(->(value) { CastQueries.by_integer(value) })
puts "", "== casts to Float"
each_cast(->(value) { CastQueries.by_float(value) })
puts "", "== casts to BigDecimal"
each_cast(->(value) { CastQueries.by_decimal(value) })
puts "", "== casts to Boolean"
each_cast(->(value) { CastQueries.by_boolean(value) })
puts "", "== casts to Time"
each_cast(->(value) { CastQueries.by_time(value) }, true)
puts "", "== casts to DateTime"
each_cast(->(value) { CastQueries.by_datetime(value) }, true)
puts "", "== casts to Date"
each_cast(->(value) { CastQueries.by_date(value) }, true)
puts "", "== casts to ObjectId"
each_cast(->(value) { CastQueries.by_id(value) })
puts "", "== casts to Array"
each_cast(->(value) { CastQueries.by_list(value) })
puts "", "== casts to Hash"
each_cast(->(value) { CastQueries.by_hash(value) })

def asked(what)
  puts what + ": " + yield.inspect
rescue StandardError => e
  puts what + ": raises " + e.class.name.to_s
end

puts "", "== values of a request"
asked("text") { RequestQueries.by_name(given("a")) }
asked("an operator") { RequestQueries.by_name(given({ "$ne" => "x" })) }
asked("an operator for a number") { RequestQueries.by_tons(given({ "$gt" => "" })) }
asked("an operator in a list") { RequestQueries.by_name(given([{ "$ne" => "x" }])) }
asked("an operator for a list") { RequestQueries.by_tag(given({ "$ne" => "x" })) }
asked("an operator for a Hash") { RequestQueries.by_extra(given({ "$ne" => "x" })) }
asked("a Hash") { RequestQueries.by_name(given({ "a" => "x" })) }
asked("a list") { RequestQueries.by_name(given(["a", "b"])) }
asked("text for a number") { RequestQueries.by_tons(given("10")) }
asked("in a list") { RequestQueries.by_names(given(["a", "b"])) }
asked("in one") { RequestQueries.by_names(given("a")) }
asked("in an operator") { RequestQueries.by_names(given({ "$ne" => "x" })) }
asked("in a list with an operator") { RequestQueries.by_names(given(["a", { "$ne" => "x" }])) }
asked("find_by text") { RequestQueries.found(given("b")) }
asked("find_by an operator") { RequestQueries.found(given({ "$ne" => "x" })) }
asked("exists? with an operator") { RequestQueries.named?(given({ "$ne" => "x" })) }
asked("exists? by an id") { RequestQueries.there?(given("000000000000000000000001")) }
asked("exists? by an operator") { RequestQueries.there?(given({ "$ne" => "x" })) }

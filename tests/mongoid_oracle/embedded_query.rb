# What Mongoid 9.1.1 answers when the documents inside another are searched, which it
# does in memory, and what it sends when those that are found are removed.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/embedded_query.rb > tests/mongoid_oracle/embedded_query.expected
#
# tests/mongoid_embedded_query_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_embedded_query_#{Process.pid}"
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

puts "Recorded by embedded_query.rb. Don't edit."

# == app/models/parcel.rb
class Parcel
  include Mongoid::Document
  field :name, type: String
  embeds_many :inspections
end

# == app/models/inspection.rb
class Inspection
  include Mongoid::Document
  field :inspector, type: String
  field :score, type: Integer
  field :ok, type: Mongoid::Boolean
  field :on, type: Date
  field :tags, type: Array
  embedded_in :parcel
  scope :passed, -> { where(:score.gte => 5) }
  before_destroy { puts "  inspection before_destroy " + inspector.to_s }

  def self.by(name)
    where(inspector: name)
  end
end

# == app/models/embedded_queries.rb
class EmbeddedQueries
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.names(list)
    list.map { |one| one.inspector.to_s }.join(",")
  end

  def self.made(name)
    parcel = Parcel.new(name: name)
    parcel.inspections.build(inspector: "cy", score: 5, ok: true, on: "2026-03-01", tags: ["a", "b"])
    parcel.inspections.build(inspector: "abe", score: 9, ok: false, on: "2026-01-01", tags: ["b"])
    parcel.inspections.build(inspector: "bob", score: 2, ok: true)
    parcel.inspections.build(inspector: "dot", ok: false, tags: [])
    parcel.inspections.build(inspector: "abe", score: 5, on: "2026-02-01")
    parcel.save
    Parcel.find_by(name: name)
  end

  def self.conditions
    parcel = made("conditions")
    told("one", names(parcel.inspections.where(inspector: "abe")))
    told("two", names(parcel.inspections.where(inspector: "abe", score: 5)))
    told("none", "[" + names(parcel.inspections.where(inspector: "zed")) + "]")
    told("cast", names(parcel.inspections.where(score: "5")))
    told("nil", names(parcel.inspections.where(score: nil)))
    told("a boolean", names(parcel.inspections.where(ok: true)))
    told("a date", names(parcel.inspections.where(on: "2026-01-01")))
    told("one of a list", names(parcel.inspections.where(tags: "b")))
    told("a whole list", names(parcel.inspections.where(tags: ["b"])))
    told("gt", names(parcel.inspections.where(:score.gt => 5)))
    told("gte", names(parcel.inspections.where(:score.gte => 5)))
    told("lt", names(parcel.inspections.where(:score.lt => 5)))
    told("lte", names(parcel.inspections.where(:score.lte => 5)))
    told("ne", names(parcel.inspections.where(:score.ne => 5)))
    told("in", names(parcel.inspections.where(:inspector.in => ["cy", "dot"])))
    told("nin", names(parcel.inspections.where(:inspector.nin => ["cy", "dot"])))
    told("in, with nil", names(parcel.inspections.where(:score.in => [2, nil])))
    told("between", names(parcel.inspections.where(:score.gt => 2, :score.lt => 9)))
    told("a method's", names(parcel.inspections.gt(score: 5)))
    told("chained", names(parcel.inspections.where(inspector: "abe").where(score: 9)))
    told("the same field twice", "[" + names(parcel.inspections.where(inspector: "abe").where(inspector: "cy")) + "]")
    told("by id", names(parcel.inspections.where(id: parcel.inspections.last.id)))
  end

  def self.order
    parcel = made("order")
    told("up", names(parcel.inspections.order_by(inspector: :asc)))
    told("down", names(parcel.inspections.order_by(inspector: :desc)))
    told("nil up", names(parcel.inspections.order_by(score: :asc)))
    told("nil down", names(parcel.inspections.order_by(score: :desc)))
    told("by two", names(parcel.inspections.order_by(inspector: :asc, score: :asc)))
    told("one after the other", names(parcel.inspections.order_by(score: :desc).order_by(inspector: :asc)))
    told("a boolean", parcel.inspections.order_by(ok: :asc, inspector: :asc).map { |one| one.ok.inspect }.join(","))
    told("a date", parcel.inspections.order_by(on: :asc).map { |one| one.on.to_s }.join(","))
    told("with conditions", names(parcel.inspections.where(:score.gt => 1).order_by(score: :desc, inspector: :asc)))
    told("the list is as it was", names(parcel.inspections))
  end

  def self.pages
    parcel = made("pages")
    told("limit", names(parcel.inspections.limit(2)))
    told("skip", names(parcel.inspections.skip(3)))
    told("both", names(parcel.inspections.skip(1).limit(2)))
    told("sorted", names(parcel.inspections.order_by(inspector: :asc, score: :asc).skip(1).limit(2)))
    told("too far", "[" + names(parcel.inspections.skip(9)) + "]")
    told("limit 0", "[" + names(parcel.inspections.limit(0)) + "]")
    told("first after one", parcel.inspections.skip(1).first.inspector.to_s + " " + parcel.inspections.skip(1).first(2).length.to_s)
    told("last of two", parcel.inspections.limit(2).last.inspector.to_s + " " + parcel.inspections.limit(2).last(3).length.to_s)
    told("counts", parcel.inspections.skip(1).count.to_s + " " + parcel.inspections.skip(1).size.to_s + " " + parcel.inspections.skip(1).length.to_s + " " + parcel.inspections.limit(2).to_a.size.to_s)
    told("exists", parcel.inspections.skip(9).exists?.to_s + " " + parcel.inspections.skip(9).empty?.to_s + " " + parcel.inspections.skip(9).any?.to_s)
    told("pluck", parcel.inspections.skip(1).limit(2).pluck(:inspector).inspect)
    told("distinct", parcel.inspections.limit(2).distinct(:inspector).inspect)
    told("find_by", parcel.inspections.skip(1).find_by(inspector: "abe").score.to_s)
    told("a string", names(parcel.inspections.limit("2")))
  end

  def self.answers
    parcel = made("answers")
    some = parcel.inspections.where(:score.gte => 5)
    told("first", some.first.inspector.to_s + " " + parcel.inspections.where(inspector: "zed").first.nil?.to_s)
    told("last", some.last.inspector.to_s + " " + parcel.inspections.where(inspector: "zed").last.nil?.to_s)
    told("first, sorted", some.order_by(score: :desc).first.inspector.to_s)
    told("last, sorted", some.order_by(inspector: :asc).last.inspector.to_s)
    told("first 2", names(some.first(2)))
    told("last 2", names(some.last(2)))
    told("count", some.count.to_s + " " + some.size.to_s + " " + some.to_a.length.to_s)
    told("count of a page", some.limit(1).count.to_s + " " + some.limit(1).size.to_s)
    told("exists", some.exists?.to_s + " " + parcel.inspections.where(inspector: "zed").exists?.to_s)
    told("empty", some.empty?.to_s + " " + parcel.inspections.where(inspector: "zed").empty?.to_s)
    told("any", some.any?.to_s + " " + parcel.inspections.where(inspector: "zed").any?.to_s)
    told("pluck", some.pluck(:inspector).inspect)
    told("pluck two", some.pluck(:inspector, :score).inspect)
    told("pluck of the list", parcel.inspections.pluck(:score).inspect)
    told("distinct", parcel.inspections.distinct(:inspector).inspect + " " + some.distinct(:score).inspect)
    told("find_by", parcel.inspections.find_by(inspector: "bob").score.to_s)
    told("find", some.find(parcel.inspections.first.id).inspector.to_s)
    told("a scope", names(parcel.inspections.passed))
    told("a scope of some", names(parcel.inspections.where(inspector: "abe").passed))
    told("a class method", names(parcel.inspections.by("abe")))
    told("each", some.each_with_index.map { |one, i| i.to_s + one.inspector.to_s }.join(","))
    told("exists with conditions", parcel.inspections.exists?(inspector: "bob").to_s + " " + parcel.inspections.where(ok: true).exists?(inspector: "abe").to_s)
    told("exists by id", parcel.inspections.exists?(parcel.inspections.first.id).to_s)
    told("include", some.include?(parcel.inspections.first).to_s + " " + some.include?(parcel.inspections.to_a[2]).to_s)
    told("the same documents", some.first.equal?(parcel.inspections.first).to_s)
    found = parcel.inspections.find_by(inspector: "nobody")
    told("find_by of none", found.nil?.to_s)
  rescue Mongoid::Errors::DocumentNotFound => e
    told("find_by of none", e.message.to_s.split("\n").map { |line| line.strip }.join(" ").strip)
  end

  def self.unsaved
    parcel = made("unsaved")
    parcel.inspections.build(inspector: "new", score: 7)
    told("found", names(parcel.inspections.where(:score.gt => 5)))
    told("counted", parcel.inspections.where(:score.gt => 5).count.to_s + " " + parcel.inspections.count.to_s)
    parcel.inspections.first.score = 8
    told("by what it is now", names(parcel.inspections.where(score: 8)))
    some = parcel.inspections.where(score: 1)
    parcel.inspections.last.score = 1
    told("made before", names(some))
    some = parcel.inspections.where(:score.gt => 1)
    told("before", names(some))
    parcel.inspections.delete(parcel.inspections.first)
    parcel.inspections.build(inspector: "eve", score: 6)
    told("after one left and one came", names(some))
    some.last.score = 0
    told("after one changed", names(some) + " " + some.count.to_s + " " + some.where(:score.gt => 0).count.to_s)
  end

  def self.changed
    parcel = made("changed")
    one = parcel.inspections.where(inspector: "bob").first
    one.score = 3
    told("saved", one.save.to_s + " " + parcel.inspections.to_a[2].score.to_s)
  end

  def self.deleted
    parcel = made("deleted")
    told("delete_all", parcel.inspections.delete_all(inspector: "abe").to_s + " " + names(parcel.inspections))
    told("of none", parcel.inspections.delete_all(inspector: "abe").to_s)
    told("where", parcel.inspections.where(inspector: "bob").delete_all.to_s + " " + names(parcel.inspections))
  end

  def self.destroyed
    parcel = made("destroyed")
    told("destroy_all", parcel.inspections.destroy_all(inspector: "abe").to_s + " " + names(parcel.inspections))
    told("where", parcel.inspections.where(:score.lt => 5).destroy_all.to_s + " " + names(parcel.inspections))
    told("of none", parcel.inspections.where(inspector: "zed").destroy_all.to_s + " " + parcel.inspections.where(inspector: "zed").delete_all.to_s)
    told("the rest", parcel.inspections.where(:inspector.in => ["cy", "dot"]).delete_all.to_s + " [" + names(parcel.inspections) + "]")
  end

  def self.removed_unsaved
    parcel = Parcel.new(name: "not saved")
    parcel.inspections.build(inspector: "ann")
    parcel.inspections.build(inspector: "bob")
    told("delete_all", parcel.inspections.delete_all(inspector: "ann").to_s + " " + names(parcel.inspections))
    told("where", parcel.inspections.where(inspector: "ann").delete_all.to_s)
    told("saved", parcel.save.to_s)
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

puts "", "== conditions"
SEEN.clear
EmbeddedQueries.conditions
puts "", "== order"
SEEN.clear
EmbeddedQueries.order
puts "", "== pages"
SEEN.clear
EmbeddedQueries.pages
puts "", "== answers"
SEEN.clear
EmbeddedQueries.answers
puts "", "== unsaved"
SEEN.clear
EmbeddedQueries.unsaved
puts "", "== changed"
SEEN.clear
EmbeddedQueries.changed
stored("parcels", "changed")
puts "", "== deleted"
SEEN.clear
EmbeddedQueries.deleted
stored("parcels", "deleted")
puts "", "== destroyed"
SEEN.clear
EmbeddedQueries.destroyed
stored("parcels", "destroyed")
puts "", "== removed, unsaved"
SEEN.clear
EmbeddedQueries.removed_unsaved
stored("parcels", "not saved")

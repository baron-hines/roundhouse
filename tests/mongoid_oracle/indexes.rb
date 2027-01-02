# What Mongoid 9.1.1 sends for the indexes its documents declare, and what it answers.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/indexes.rb > tests/mongoid_oracle/indexes.expected
#
# tests/mongoid_indexes_mongo_runtime.rs gives an app the classes below and runs the
# program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_indexes_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

# Prints every index command as it is sent.
class Sent
  def started(event)
    c = event.command
    case event.command_name
    when "createIndexes" then c["indexes"].each { |one| puts "  sends create " + c["createIndexes"] + " " + shown(one) }
    when "dropIndexes" then puts "  sends drop " + c["dropIndexes"] + " " + shown(c["index"])
    when "listIndexes" then puts "  sends list " + c["listIndexes"]
    end
  end

  def succeeded(event) = nil
  def failed(event) = nil
end
Mongoid.default_client.subscribe(Mongo::Monitoring::COMMAND, Sent.new)

# What the program does without Mongoid. The app's test has its own.
module Raw
  CLIENT = Mongo::Client.new(ENV.fetch("MONGODB_URI"), database: OWN)

  def self.indexes(name)
    CLIENT[name].indexes.to_a
  end

  def self.drop(name)
    CLIENT[name].drop
  end
end

puts "Recorded by indexes.rb. Don't edit."

# What the tasks db:mongoid:create_indexes and db:mongoid:remove_indexes run. The app has its own.
module Tasks
  def self.create = Mongoid::Tasks::Database.create_indexes([Depot, Bay, Plain, Twin])
  def self.remove = Mongoid::Tasks::Database.remove_indexes([Depot, Bay, Plain, Twin])
end

# First: Mongoid asks it for the names of its fields when Depot's indexes are declared.
# == app/models/bay.rb
class Bay
  include Mongoid::Document
  field :num, as: :number, type: Integer
  embedded_in :depot
  index({ number: 1 })
end

# == app/models/depot.rb
class Depot
  include Mongoid::Document
  field :code, type: String
  field :n, as: :name, type: String
  field :rate, type: Integer
  field :seen_at, type: Time
  embeds_many :bays
  index({ code: 1 }, { unique: true })
  index({ name: 1, rate: -1 })
  index({ rate: 1 }, { name: "by_rate", sparse: true, background: true })
  index({ seen_at: 1 }, { expire_after_seconds: 3600 })
  index({ "bays.number" => 1 })
  # Declared again, by the same keys: the first stays.
  index({ code: 1 }, { sparse: true })
  # The same keys in another order are another index.
  index({ rate: -1, name: 1 })
end

# == app/models/plain.rb
class Plain
  include Mongoid::Document
  field :code, type: String
end

# == app/models/twin.rb
class Twin
  include Mongoid::Document
  field :code, type: String
  index({ code: 1 }, { unique: true })
end

# == program
def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  else value.inspect
  end
end

def listed(name)
  Raw.indexes(name).each do |one|
    has = {}
    one.each { |option, value| has[option.to_s] = value unless option.to_s == "v" }
    puts "  has " + shown(has)
  end
end

puts "", "== created"
puts "  " + Depot.create_indexes.to_s
listed("depots")
puts "", "== created again"
puts "  " + Depot.create_indexes.to_s
puts "", "== none declared"
puts "  " + Plain.create_indexes.to_s + " " + Plain.remove_indexes.to_s
puts "", "== unique"
Depot.create!(code: "a")
begin
  Depot.create!(code: "a")
  puts "  saved"
rescue Mongo::Error::OperationFailure => e
  puts "  refused " + e.code.to_s
end
puts "", "== over duplicates"
Twin.create!(code: "a")
Twin.create!(code: "a")
begin
  Twin.create_indexes
  puts "  created"
rescue Mongo::Error::OperationFailure => e
  puts "  refused " + e.code.to_s
end
listed("twins")
puts "", "== removed"
puts "  " + Depot.remove_indexes.to_s
listed("depots")
puts "", "== removed, no collection"
Raw.drop("twins")
puts "  " + Twin.remove_indexes.to_s
puts "", "== task create"
Tasks.create
listed("depots")
puts "", "== task remove"
Tasks.remove
listed("depots")

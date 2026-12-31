# What Mongoid 9.1.1 does and says when a document is saved, found, listed and
# counted. Needs the mongoid gem and a MongoDB server, on which it makes a
# database of its own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/saves.rb > tests/mongoid_oracle/saves.expected
#
# tests/mongoid_create_find_mongo_runtime.rs gives an app the models below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_saves_#{Process.pid}"
Mongoid.configure { |config| config.clients.default = { uri: "#{ENV.fetch("MONGODB_URI")}/#{OWN}" } }
at_exit { Mongoid.default_client.database.drop }

def raw(collection)
  Mongoid.default_client[collection].find.to_a
end

puts "Recorded by saves.rb. Don't edit."

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  field :wt, as: :weight, type: Integer
  field :tags, type: Array
  field :seen, type: Array, default: -> { [] }

  validates :name, presence: true
  validates :name, length: { minimum: 5 }, on: :strict

  before_save :note_save
  before_create :note_create
  after_create :say_created
  after_save :say_saved

  def note_save
    seen.push("before_save " + new_record?.to_s + " " + created_at.nil?.to_s)
    throw :abort if name == "halted in before_save"
  end

  def note_create
    seen.push("before_create " + new_record?.to_s + " " + created_at.nil?.to_s)
    throw :abort if name == "halted in before_create"
  end

  def say_created
    puts "  after_create " + new_record?.to_s
  end

  def say_saved
    puts "  after_save " + new_record?.to_s
  end
end

# == app/models/note.rb
class Note
  include Mongoid::Document
  include Mongoid::Timestamps::Created
  store_in collection: "jottings"
  field :text, type: String
  after_commit :say_committed

  def say_committed
    puts "  after_commit " + new_record?.to_s
  end
end

# == app/models/mark.rb
class Mark
  include Mongoid::Document
  include Mongoid::Timestamps::Updated
  field :text, type: String
  field :updated_at, type: Time
end

# == program
ID = "64b7f0c2a1d3e4f5a6b7c8d9"

def shown(key, value)
  case value
  when Time then Time.now - value < 60 ? "now" : value.utc.iso8601(3)
  when BSON::ObjectId then value.to_s == ID ? "ID" : "an id"
  when Array then "[" + value.map { |item| shown("", item) }.join(", ") + "]"
  else value.inspect
  end
end

def held(collection)
  documents = raw(collection)
  puts "  " + collection + ": " + documents.length.to_s
  documents.each { |doc| puts "    " + doc.map { |key, value| key.to_s + ": " + shown(key.to_s, value) }.join(", ") }
end

def state(document)
  puts "  new_record? " + document.new_record?.to_s + ", persisted? " + document.persisted?.to_s + ", errors " + document.errors.to_a.inspect
end

def raised
  yield
  puts "  raises nothing"
rescue StandardError => e
  puts "  raises " + e.class.name.to_s, e.message.to_s
end

puts "", "== nothing is there"
puts "  " + Crate.count.to_s + " " + Crate.all.to_a.length.to_s
held("crates")

puts "", "== create"
crate = Crate.new(name: "a", weight: "12", tags: ["x", 1])
puts "  " + crate.changed?.to_s + " " + crate.previously_new_record?.to_s
crate = Crate.create(name: "a", weight: "12", tags: ["x", 1])
state(crate)
puts "  " + crate.changed?.to_s + " " + crate.previously_new_record?.to_s
held("crates")

puts "", "== create, invalid"
state(Crate.create(weight: 1))

puts "", "== create!, invalid"
raised { Crate.create!(weight: 1) }

puts "", "== save, invalid"
blank = Crate.new
puts "  " + blank.save.to_s
state(blank)

puts "", "== save!, invalid"
raised { blank.save! }

puts "", "== the same one, made valid"
blank.name = "b"
puts "  " + blank.save!.to_s
state(blank)

puts "", "== save without validation"
bare = Crate.new
puts "  " + bare.save(validate: false).to_s
state(bare)

refused = Crate.new
puts "  " + refused.save.to_s + " " + refused.save(validate: false).to_s
state(refused)
refused = Crate.new(name: "halted in before_save")
refused.name = nil
puts "  " + refused.valid?.to_s
refused.name = "halted in before_save"
puts "  " + refused.save(validate: false).to_s
state(refused)
raised { refused.save!(validate: false) }

puts "", "== halted"
["halted in before_save", "halted in before_create"].each do |name|
  halted = Crate.new(name: name)
  puts "  " + halted.save.to_s
  state(halted)
  raised { halted.save! }
  raised { Crate.create!(name: name) }
end
held("crates")

puts "", "== an id given"
given = Crate.new(name: "c")
given.id = BSON::ObjectId.from_string(ID)
puts "  " + given.save.to_s
puts "  " + Crate.find(ID).name.to_s + " " + Crate.find(given.id).name.to_s + " " + Crate.find(ID.upcase).name.to_s

puts "", "== an id that is taken"
again = Crate.new(name: "d")
again.id = BSON::ObjectId.from_string(ID)
begin
  again.save
rescue StandardError => e
  puts "  raises " + e.class.name.to_s
end
puts "  new_record? " + again.new_record?.to_s

puts "", "== no id"
nameless = Crate.new(name: "c")
nameless.id = nil
begin
  nameless.save!
  puts "  saved"
rescue StandardError
  puts "  raises"
end
state(nameless)
puts "  " + raw("crates").length.to_s

puts "", "== read only"
sealed = Crate.new
sealed.readonly!
raised { sealed.save }
raised { sealed.save(validate: false) }
state(sealed)
puts "  " + sealed.created_at.inspect

puts "", "== in a context"
short = Crate.new(name: "abc")
puts "  " + short.save(context: :strict).to_s
state(short)
short.name = "abcdef"
puts "  " + short.save(context: :strict).to_s

puts "", "== find"
found = Crate.find(crate.id.to_s)
state(found)
puts "  " + (found.id == crate.id).to_s + " " + (found == crate).to_s + " " + found.name.inspect + " " + found.weight.inspect + " " + found.tags.inspect
puts "  " + found.created_at.class.name.to_s.include?("Time").to_s + " " + (found.created_at == found.updated_at).to_s + " " + found.changed?.to_s + " " + found.previously_new_record?.to_s

puts "", "== find, not there"
raised { Crate.find("0123456789abcdef01234567") }
raised { Crate.find(BSON::ObjectId.from_string("0123456789abcdef01234567")) }
raised { Crate.find("nope") }
raised { Crate.find("") }
raised { Crate.find(7) }
raised { Crate.find(nil) }
raised { Note.find(ID) }

puts "", "== all and count"
puts "  " + Crate.all.map { |one| one.name.inspect }.join(" ")
puts "  " + Crate.count.to_s + " " + Crate.all.count.to_s + " " + Note.count.to_s

puts "", "== the timestamps"
Note.create!(text: "one")
Note.create!(text: "two", created_at: Time.utc(2026, 1, 2))
Mark.create!(text: "one")
Mark.create!(text: "two", updated_at: Time.utc(2026, 1, 2))
Crate.create!(name: "e", created_at: Time.utc(2026, 1, 2))
Crate.create!(name: "f", updated_at: Time.utc(2026, 1, 2))
held("jottings")
held("marks")
held("crates")

puts "", "== more than the server sends at once"
250.times { |i| Mark.create!(text: "many " + i.to_s) }
marks = Mark.all.to_a
puts "  " + marks.length.to_s + " " + Mark.count.to_s + " " + marks.map { |mark| mark.text }.uniq.length.to_s + " " + marks[-1].text.to_s

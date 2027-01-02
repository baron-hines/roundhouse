# What Mongoid 9.1.1 sends and answers when documents embedded in another are added,
# changed and removed.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/embedded_write.rb > tests/mongoid_oracle/embedded_write.expected
#
# tests/mongoid_embedded_write_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_embedded_write_#{Process.pid}"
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

puts "Recorded by embedded_write.rb. Don't edit."

# == app/models/parcel.rb
class Parcel
  include Mongoid::Document
  field :name, type: String
  field :note, type: String
  embeds_many :inspections
  embeds_one :label
  embeds_many :halts, class_name: "Stop", store_as: "st"
end

# == app/models/inspection.rb
class Inspection
  include Mongoid::Document
  field :inspector, type: String
  field :score, type: Integer
  embedded_in :parcel
  embeds_many :remarks
end

# == app/models/remark.rb
class Remark
  include Mongoid::Document
  field :text, type: String
  embedded_in :inspection
end

# == app/models/label.rb
class Label
  include Mongoid::Document
  field :code, type: String
  field :size, type: Integer
  embedded_in :parcel
end

# == app/models/stop.rb
class Stop
  include Mongoid::Document
  field :pl, as: :place, type: String
  embedded_in :parcel
end

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  include Mongoid::Timestamps
  field :name, type: String
  embeds_many :slats, cascade_callbacks: true
  embeds_many :nails
  embeds_one :lid, cascade_callbacks: true
  embeds_many :tags, cascade_callbacks: true
  before_save { puts "  crate before_save" }
  after_save { puts "  crate after_save" }
end

# == app/models/slat.rb
class Slat
  include Mongoid::Document
  include Mongoid::Timestamps
  field :wood, type: String
  embedded_in :crate
  validates :wood, presence: true
  before_save { puts "  slat before_save " + wood.to_s }
  after_save { puts "  slat after_save " + wood.to_s }
  before_create { puts "  slat before_create " + wood.to_s }
  after_create { puts "  slat after_create " + wood.to_s }
  before_update { puts "  slat before_update " + wood.to_s }
  after_update { puts "  slat after_update " + wood.to_s }
  before_destroy { puts "  slat before_destroy " + wood.to_s }
  after_destroy { puts "  slat after_destroy " + wood.to_s }
end

# == app/models/nail.rb
class Nail
  include Mongoid::Document
  field :gauge, type: Integer
  embedded_in :crate
  validates :gauge, presence: true
  before_save { puts "  nail before_save " + gauge.to_s }
  after_create { puts "  nail after_create " + gauge.to_s }
  before_destroy { puts "  nail before_destroy " + gauge.to_s }
end

# == app/models/lid.rb
class Lid
  include Mongoid::Document
  field :hue, type: String
  embedded_in :crate
  before_save { puts "  lid before_save " + hue.to_s }
  after_save { puts "  lid after_save " + hue.to_s }
  before_destroy { puts "  lid before_destroy " + hue.to_s }
  after_destroy { puts "  lid after_destroy " + hue.to_s }
  after_commit { puts "  lid after_commit " + hue.to_s }
end

# == app/models/tag.rb
class Tag
  include Mongoid::Document
  field :word, type: String
  embedded_in :crate, touch: false
  after_save { puts "  tag after_save " + word.to_s }
end

# == app/models/embedded_writes.rb
class EmbeddedWrites
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.names(parcel)
    parcel.inspections.map { |one| one.inspector.to_s }.join(",")
  end

  # Read again, so that it holds what is stored.
  def self.made(name)
    parcel = Parcel.new(name: name)
    parcel.inspections.build(inspector: "ann")
    parcel.inspections.build(inspector: "bob")
    parcel.save
    Parcel.find_by(name: name)
  end

  def self.new_parent
    parcel = Parcel.new(name: "new")
    parcel.inspections.build(inspector: "ann")
    parcel.inspections << Inspection.new(inspector: "bob")
    told("before", names(parcel) + " " + parcel.inspections.count.to_s + " " + parcel.inspections.first.new_record?.to_s + " " + parcel.changed?.to_s)
    parcel.label = Label.new(code: "c")
    told("save", parcel.save.to_s)
    told("after", parcel.inspections.count.to_s + " " + parcel.inspections.first.new_record?.to_s + " " + parcel.label.persisted?.to_s + " " + parcel.changed?.to_s)
    told("its parent", (parcel.inspections.last.parcel == parcel).to_s + " " + (parcel.label.parcel == parcel).to_s)
  end

  def self.pushes
    parcel = made("push")
    parcel.inspections << Inspection.new(inspector: "cy")
    parcel.inspections.push(Inspection.new(inspector: "dee"))
    told("one each", names(parcel) + " " + parcel.inspections.last.persisted?.to_s)
    parcel.inspections.concat([Inspection.new(inspector: "eve"), Inspection.new(inspector: "fay")])
    told("two", names(parcel) + " " + parcel.inspections.last.persisted?.to_s)
    parcel.halts << Stop.new(place: "dock")
  end

  def self.creates
    parcel = made("create")
    one = parcel.inspections.create(inspector: "cy", score: "4")
    told("create", one.persisted?.to_s + " " + one.score.inspect + " " + (one.parcel == parcel).to_s)
    two = parcel.inspections.create!(inspector: "dee")
    told("create!", two.persisted?.to_s + " " + names(parcel))
  end

  def self.built
    parcel = made("built")
    one = parcel.inspections.build(inspector: "cy")
    told("built", one.new_record?.to_s + " " + parcel.changed?.to_s + " " + parcel.inspections.size.to_s + " " + parcel.inspections.count.to_s)
    told("save", parcel.save.to_s + " " + one.persisted?.to_s + " " + parcel.changed?.to_s)
    parcel.inspections.build(inspector: "dee")
    parcel.inspections.build(inspector: "eve")
    told("two", parcel.save.to_s + " " + names(parcel))
    told("again", parcel.save.to_s)
  end

  def self.built_alone
    parcel = made("alone")
    one = parcel.inspections.build(inspector: "cy")
    told("save", one.save.to_s + " " + one.persisted?.to_s)
    one.score = 9
    told("saved again", one.save.to_s + " " + one.changed?.to_s)
    label = Label.new(code: "x")
    label.parcel = parcel
    told("label", label.save.to_s + " " + parcel.label.code.to_s)
  end

  def self.changes
    parcel = made("change")
    parcel.inspections.first.inspector = "zed"
    told("changed", parcel.changed?.to_s + " " + parcel.inspections.first.changed?.to_s + " " + parcel.changes.keys.join(","))
    told("save", parcel.save.to_s + " " + parcel.changed?.to_s)
    parcel.inspections.first.score = 1
    parcel.inspections.last.score = 2
    parcel.note = "n"
    told("three", parcel.save.to_s)
    parcel.inspections.last.inspector = nil
    told("nil", parcel.save.to_s)
  end

  def self.saves_one
    parcel = made("one")
    one = parcel.inspections.last
    one.inspector = "zed"
    told("save", one.save.to_s + " " + parcel.changed?.to_s)
    told("update", one.update(score: 5).to_s)
    told("unchanged", one.save.to_s)
    parcel.note = "kept back"
    one.score = 6
    told("alone", one.save.to_s + " " + parcel.changed?.to_s)
    told("found", parcel.inspections.find(one.id).update(score: 7).to_s)
  end

  def self.singles
    parcel = made("single")
    parcel.label = Label.new(code: "c", size: 1)
    told("assigned", parcel.label.persisted?.to_s)
    parcel.label.code = "d"
    told("changed", parcel.save.to_s)
    told("itself", parcel.label.update(size: 2).to_s)
    parcel.label = Label.new(code: "e")
    told("another", parcel.label.code.to_s)
    parcel.label = nil
    told("none", parcel.label.nil?.to_s)
  end

  def self.single_made
    parcel = made("made one")
    parcel.build_label(code: "b")
    told("built", parcel.label.new_record?.to_s)
    told("save", parcel.save.to_s + " " + parcel.label.persisted?.to_s)
    parcel.create_label(code: "c")
    told("created", parcel.label.code.to_s + " " + parcel.label.persisted?.to_s)
    label = parcel.label
    told("destroy", label.destroy.to_s + " " + label.destroyed?.to_s + " " + parcel.label.nil?.to_s)
  end

  def self.removes
    parcel = made("remove")
    one = parcel.inspections.first
    told("destroy", one.destroy.to_s + " " + one.destroyed?.to_s + " " + names(parcel))
    two = parcel.inspections.first
    told("delete", (parcel.inspections.delete(two) == two).to_s + " " + two.destroyed?.to_s + " " + names(parcel))
    told("save", parcel.save.to_s)
    told("not in it", parcel.inspections.delete(two).nil?.to_s)
  end

  def self.reindexes
    parcel = made("reindex")
    parcel.inspections << Inspection.new(inspector: "cy")
    parcel.inspections.first.destroy
    parcel.inspections.last.inspector = "zed"
    told("save", parcel.save.to_s + " " + names(parcel))
    parcel.inspections.first.delete
    told("one left", parcel.inspections.first.update(score: 3).to_s)
  end

  def self.clears
    parcel = made("clear")
    parcel.inspections.clear
    told("clear", parcel.inspections.size.to_s)
    told("save", parcel.save.to_s)
    other = made("delete all")
    told("delete_all", other.inspections.delete_all.to_s + " " + other.inspections.size.to_s)
    third = made("destroy all")
    told("destroy_all", third.inspections.destroy_all.to_s + " " + third.inspections.size.to_s)
  end

  def self.mixed
    parcel = made("mixed")
    parcel.inspections.first.score = 1
    parcel.inspections.build(inspector: "cy")
    told("changed and added", parcel.save.to_s)
    parcel.note = "n"
    parcel.inspections.build(inspector: "dee")
    told("a field and added", parcel.save.to_s)
    parcel.inspections.build(inspector: "eve")
    parcel.halts.build(place: "dock")
    told("two lists", parcel.save.to_s)
    parcel.inspections.first.score = 2
    parcel.inspections.last.score = 3
    parcel.inspections.build(inspector: "fay")
    parcel.inspections.build(inspector: "gus")
    parcel.build_label(code: "c")
    told("everything", parcel.save.to_s + " " + names(parcel))
  end

  def self.nested
    parcel = made("nested")
    first = parcel.inspections.first
    first.remarks << Remark.new(text: "a")
    first.remarks.create(text: "b")
    told("added", first.remarks.map { |one| one.text.to_s }.join(","))
    first.remarks.last.text = "c"
    told("by the top", parcel.save.to_s)
    first.remarks.first.text = "d"
    told("by its parent", first.save.to_s)
    told("itself", first.remarks.last.update(text: "e").to_s)
    first.remarks.build(text: "f")
    first.score = 8
    told("a field and added", parcel.save.to_s)
    told("removed", first.remarks.first.destroy.to_s + " " + first.remarks.size.to_s)
  end

  def self.replaces
    parcel = made("replace")
    parcel.inspections = [Inspection.new(inspector: "x"), Inspection.new(inspector: "y")]
    told("replaced", names(parcel) + " " + parcel.inspections.first.persisted?.to_s)
    told("save", parcel.save.to_s)
    parcel.inspections = []
    told("emptied", parcel.inspections.size.to_s)
  end

  def self.among_others
    parcel = made("among")
    told("one", parcel.update(note: "n", label: Label.new(code: "c")).to_s + " " + parcel.label.persisted?.to_s)
    told("another", parcel.update(note: "m", label: Label.new(code: "d")).to_s)
    told("none", parcel.update(note: "k", label: nil).to_s + " " + parcel.label.nil?.to_s)
    told("a list", parcel.update(note: "l", inspections: [Inspection.new(inspector: "x"), Inspection.new(inspector: "y")]).to_s + " " + parcel.inspections.first.persisted?.to_s)
    parcel.inspections.last.score = 1
    told("then", parcel.save.to_s)
    parcel.assign_attributes(inspections: [], note: "j")
    told("assigned", parcel.inspections.size.to_s)
    told("empty", parcel.save.to_s)
    parcel = made("kept")
    had = parcel.inspections.to_a
    told("turned around", parcel.update(note: "n", inspections: had.reverse).to_s)
    had.first.score = 5
    told("one kept", parcel.update(note: "m", inspections: [had.first, Inspection.new(inspector: "z")]).to_s)
    parcel.assign_attributes(inspections: [Inspection.new(inspector: "x")])
    parcel.reload
    parcel.note = "l"
    told("read again", parcel.save.to_s)
    parcel.assign_attributes(inspections: [])
    parcel.reload
    parcel.note = "k"
    told("and again", parcel.save.to_s + " " + parcel.inspections.size.to_s)
    added = Inspection.new(inspector: "w")
    parcel.assign_attributes(inspections: [added])
    told("one saved first", added.save.to_s)
    told("then the rest", parcel.save.to_s)
    crate = Crate.create(name: "among too")
    told("with callbacks", crate.update(lid: Lid.new(hue: "red"), slats: [Slat.new(wood: "oak")]).to_s)
    told("refused", crate.update(slats: [Slat.new(wood: "")]).to_s)
  end

  def self.owned
    parcel = made("owned")
    one = Inspection.new(inspector: "cy")
    one.parcel = parcel
    told("in it", names(parcel) + " " + one.new_record?.to_s)
    told("save", one.save.to_s + " " + one.persisted?.to_s)
    fresh = Parcel.new(name: "owned too")
    two = fresh.inspections.build(inspector: "dee")
    told("the parent with it", two.save.to_s + " " + two.persisted?.to_s + " " + fresh.persisted?.to_s)
    begin
      Inspection.new(inspector: "eve").save
    rescue Mongoid::Errors::NoParent => e
      told("none", e.message.to_s.split("\n")[2].to_s.strip)
    end
    begin
      Parcel.new(name: "unsaved").inspections.create(inspector: "fay")
    rescue Mongoid::Errors::UnsavedDocument => e
      told("unsaved", e.message.to_s.split("\n")[2].to_s.strip)
    end
  end

  def self.copied
    parcel = made("copied")
    parcel.label = Label.new(code: "c")
    copy = parcel.dup
    told("copy", names(copy) + " " + copy.label.code.to_s + " " + copy.new_record?.to_s + " " + copy.inspections.first.new_record?.to_s)
    told("ids", (copy.id == parcel.id).to_s + " " + (copy.inspections.first.id == parcel.inspections.first.id).to_s + " " + (copy.label.id == parcel.label.id).to_s)
    copy.name = "the copy"
    copy.inspections.first.inspector = "zed"
    told("save", copy.save.to_s + " " + names(parcel))
  end

  def self.emptied
    parcel = made("emptied")
    parcel.inspections.delete_all
    told("again", parcel.inspections.delete_all.to_s)
    parcel.inspections << Inspection.new(inspector: "cy")
    parcel.inspections.clear
    parcel.inspections.clear
    told("cleared twice", parcel.inspections.size.to_s)
    parcel.inspections.concat([Inspection.new(inspector: "dee")])
    told("one", names(parcel))
    told("reloaded", names(parcel.reload))
  end

  def self.parent_gone
    parcel = made("gone")
    told("destroy", parcel.destroy.to_s + " " + parcel.destroyed?.to_s + " " + parcel.inspections.size.to_s)
  end

  def self.cascade_adds
    crate = Crate.create(name: "cascade add")
    crate.slats << Slat.new(wood: "oak")
    crate.slats.build(wood: "elm")
    told("save", crate.save.to_s)
    crate.nails.build(gauge: 3)
    told("without them", crate.save.to_s)
    crate.slats.concat([Slat.new(wood: "ash"), Slat.new(wood: "fir")])
    crate.lid = Lid.new(hue: "red")
  end

  def self.cascade_new
    crate = Crate.new(name: "cascade new")
    crate.slats.build(wood: "oak")
    crate.slats.build(wood: "elm")
    crate.nails.build(gauge: 3)
    crate.lid = Lid.new(hue: "red")
    told("save", crate.save.to_s + " " + crate.slats.last.persisted?.to_s + " " + crate.nails.first.changed?.to_s)
    crate.slats.first.wood = "ash"
    crate.slats.build(wood: "fir")
    crate.lid.hue = "blue"
    told("three", crate.save.to_s)
  end

  def self.cascade_single
    crate = Crate.create(name: "cascade single")
    crate.create_lid(hue: "red")
    crate.lid = Lid.new(hue: "blue")
    told("itself", crate.lid.update(hue: "green").to_s)
    crate.lid = nil
    told("none", crate.lid.nil?.to_s)
  end

  def self.cascade_changes
    crate = Crate.create(name: "cascade change")
    crate.slats.create(wood: "oak")
    crate.slats.create(wood: "elm")
    crate.nails.create(gauge: 3)
    crate.slats.first.wood = "ash"
    told("save", crate.save.to_s)
    crate.nails.first.gauge = 4
    told("without them", crate.save.to_s)
    told("itself", crate.slats.last.update(wood: "fir").to_s)
    crate.name = "cascade change"
    told("unchanged", crate.save.to_s)
  end

  def self.cascade_removes
    crate = Crate.create(name: "cascade remove")
    crate.slats.concat([Slat.new(wood: "oak"), Slat.new(wood: "elm"), Slat.new(wood: "fir")])
    told("destroy", crate.slats.first.destroy.to_s)
    crate.slats.delete(crate.slats.first)
    told("destroy_all", crate.slats.destroy_all.to_s)
    crate.slats << Slat.new(wood: "ash")
    told("the parent", crate.destroy.to_s)
  end

  def self.untouched
    crate = Crate.create(name: "untouched")
    crate.tags.create(word: "a")
    crate.tags.build(word: "b")
    told("built", crate.save.to_s)
    crate.tags.first.word = "c"
    told("by the parent", crate.save.to_s)
    told("itself", crate.tags.last.update(word: "d").to_s)
    told("destroy", crate.tags.first.destroy.to_s)
  end

  def self.invalid
    crate = Crate.create(name: "invalid")
    one = crate.slats.create(wood: "")
    told("create", one.persisted?.to_s + " " + one.errors.full_messages.join(",") + " " + crate.slats.size.to_s)
    told("the parent", crate.valid?.to_s + " " + crate.errors.full_messages.join(",") + " " + crate.save.to_s)
    other = Crate.create(name: "invalid too")
    begin
      other.slats.create!(wood: nil)
    rescue Mongoid::Errors::Validations => e
      told("create!", "refused")
    end
    told("unvalidated", other.save(validate: false).to_s)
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

puts "", "== a new parent"
SEEN.clear
EmbeddedWrites.new_parent
stored("parcels", "new")
puts "", "== adding to a stored one"
SEEN.clear
EmbeddedWrites.pushes
stored("parcels", "push")
puts "", "== create"
SEEN.clear
EmbeddedWrites.creates
stored("parcels", "create")
puts "", "== built, then the parent saved"
SEEN.clear
EmbeddedWrites.built
stored("parcels", "built")
puts "", "== built, then saved itself"
SEEN.clear
EmbeddedWrites.built_alone
stored("parcels", "alone")
puts "", "== changing one"
SEEN.clear
EmbeddedWrites.changes
stored("parcels", "change")
puts "", "== saving one"
SEEN.clear
EmbeddedWrites.saves_one
stored("parcels", "one")
puts "", "== a single one"
SEEN.clear
EmbeddedWrites.singles
stored("parcels", "single")
puts "", "== a single one, built and created"
SEEN.clear
EmbeddedWrites.single_made
stored("parcels", "made one")
puts "", "== removing one"
SEEN.clear
EmbeddedWrites.removes
stored("parcels", "remove")
puts "", "== removed, then another changed"
SEEN.clear
EmbeddedWrites.reindexes
stored("parcels", "reindex")
puts "", "== removing all"
SEEN.clear
EmbeddedWrites.clears
stored("parcels", "clear")
stored("parcels", "delete all")
stored("parcels", "destroy all")
puts "", "== several changes in one save"
SEEN.clear
EmbeddedWrites.mixed
stored("parcels", "mixed")
puts "", "== further in"
SEEN.clear
EmbeddedWrites.nested
stored("parcels", "nested")
puts "", "== replacing the list"
SEEN.clear
EmbeddedWrites.replaces
stored("parcels", "replace")
puts "", "== among other attributes"
SEEN.clear
EmbeddedWrites.among_others
stored("parcels", "among")
stored("parcels", "kept")
stored("crates", "among too")
puts "", "== given an owner"
SEEN.clear
EmbeddedWrites.owned
stored("parcels", "owned")
stored("parcels", "owned too")
puts "", "== copied"
SEEN.clear
EmbeddedWrites.copied
stored("parcels", "the copy")
puts "", "== emptied again"
SEEN.clear
EmbeddedWrites.emptied
stored("parcels", "emptied")
puts "", "== the parent destroyed"
SEEN.clear
EmbeddedWrites.parent_gone
stored("parcels", "gone")
puts "", "== callbacks of what is added"
SEEN.clear
EmbeddedWrites.cascade_adds
stored("crates", "cascade add")
puts "", "== callbacks of a new parent"
SEEN.clear
EmbeddedWrites.cascade_new
stored("crates", "cascade new")
puts "", "== callbacks of a single one"
SEEN.clear
EmbeddedWrites.cascade_single
stored("crates", "cascade single")
puts "", "== callbacks of what is changed"
SEEN.clear
EmbeddedWrites.cascade_changes
stored("crates", "cascade change")
puts "", "== callbacks of what is removed"
SEEN.clear
EmbeddedWrites.cascade_removes
stored("crates", "cascade remove")
puts "", "== one that does not touch its parent"
SEEN.clear
EmbeddedWrites.untouched
stored("crates", "untouched")
puts "", "== one that is not valid"
SEEN.clear
EmbeddedWrites.invalid
stored("crates", "invalid")
stored("crates", "invalid too")

# What Mongoid 9.1.1 sends and answers for each `dependent:` of a has_many and a
# has_one: when the owner is destroyed, and when a document leaves a relation.
# Needs the mongoid gem and a MongoDB server, on which it makes a database of its
# own and drops it:
#
#   MONGODB_URI=mongodb://127.0.0.1:27017 ruby tests/mongoid_oracle/dependent.rb > tests/mongoid_oracle/dependent.expected
#
# tests/mongoid_dependent_mongo_runtime.rs gives an app the classes below and
# runs the program below them in it.
require "mongoid"

Time.zone = "UTC"
Mongo::Logger.logger.level = Mongoid.logger.level = Logger::FATAL
OWN = "rh_oracle_dependent_#{Process.pid}"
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

puts "Recorded by dependent.rb. Don't edit."

# == app/models/destroyer.rb
class Destroyer
  include Mongoid::Document
  field :name, type: String
  has_many :parts, dependent: :destroy
  has_one :badge, dependent: :destroy

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  after_commit { puts "  after_commit " + name.to_s }
end

# == app/models/deleter.rb
class Deleter
  include Mongoid::Document
  field :name, type: String
  has_many :parts, dependent: :delete_all
  has_one :badge, dependent: :delete_all

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  after_commit { puts "  after_commit " + name.to_s }
end

# == app/models/nullifier.rb
class Nullifier
  include Mongoid::Document
  field :name, type: String
  has_many :parts, dependent: :nullify
  has_one :badge, dependent: :nullify

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  after_commit { puts "  after_commit " + name.to_s }
end

# == app/models/refuser.rb
class Refuser
  include Mongoid::Document
  field :name, type: String
  has_many :parts, dependent: :restrict_with_error
  has_one :badge, dependent: :restrict_with_error

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  after_commit { puts "  after_commit " + name.to_s }
end

# == app/models/raiser.rb
class Raiser
  include Mongoid::Document
  field :name, type: String
  has_many :parts, dependent: :restrict_with_exception
  has_one :badge, dependent: :restrict_with_exception

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  after_commit { puts "  after_commit " + name.to_s }
end

# == app/models/part.rb
class Part
  include Mongoid::Document
  field :name, type: String
  belongs_to :destroyer, optional: true
  belongs_to :deleter, optional: true
  belongs_to :nullifier, optional: true
  belongs_to :refuser, optional: true
  belongs_to :raiser, optional: true

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
end

# == app/models/badge.rb
class Badge
  include Mongoid::Document
  field :name, type: String
  belongs_to :destroyer, optional: true
  belongs_to :deleter, optional: true
  belongs_to :nullifier, optional: true
  belongs_to :refuser, optional: true
  belongs_to :raiser, optional: true

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
end

# == app/models/shelf.rb
class Shelf
  include Mongoid::Document
  field :name, type: String
  has_many :boxes, dependent: :delete_all
  has_many :labels, dependent: :restrict_with_error

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
end

# == app/models/box.rb
class Box
  include Mongoid::Document
  field :name, type: String
  field :stuck, type: Mongoid::Boolean
  belongs_to :shelf, optional: true
  has_many :labels, dependent: :destroy

  before_destroy { puts "  before_destroy " + name.to_s }
  after_destroy { puts "  after_destroy " + name.to_s }
  before_destroy { throw :abort if stuck }
end

# == app/models/label.rb
class Label
  include Mongoid::Document
  field :name, type: String
  belongs_to :shelf, optional: true
  belongs_to :box, optional: true
end

# == app/models/crate.rb
class Crate
  include Mongoid::Document
  field :name, type: String
  has_many :slats, dependent: :destroy
end

# == app/models/slat.rb
class Slat
  include Mongoid::Document
  field :name, type: String
  belongs_to :crate
  before_destroy { throw :abort if name == "nailed" }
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
    id.nil? ? "nobody" : of_text(id.to_s)
  end

  def self.of_text(id)
    all.fetch(id, "an id")
  end
end

# == app/models/destroyer_steps.rb
class DestroyerSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    owner = Destroyer.create!(name: name)
    Names.give(owner.id, "O-" + name)
    %w[1 2].each do |number|
      part = Part.create!(name: name + number, destroyer: owner)
      Names.give(part.id, "P-" + name + number)
    end
    Destroyer.find(owner.id)
  end

  def self.part(name)
    found = Part.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.destroyer_id)
  end

  def self.badge(name)
    found = Badge.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.destroyer_id)
  end

  def self.destroys
    owner = made("a")
    told("destroy", owner.destroy.to_s + " " + owner.destroyed?.to_s + " " + owner.errors.full_messages.join("; "))
    told("its parts", part("a1") + ", " + part("a2"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its parts", part("a1") + ", " + part("a2"))
  end

  def self.destroys_loaded
    owner = made("b")
    first = owner.parts.to_a.first
    told("destroy when loaded", owner.destroy.to_s + " " + first.destroyed?.to_s + " " + Names.of(first.destroyer_id))
  rescue Mongoid::Errors::DeleteRestriction
    told("raises", "when loaded")
  end

  def self.without
    empty = Destroyer.create!(name: "c")
    Names.give(empty.id, "O-c")
    told("with none", Destroyer.find(empty.id).destroy.to_s)
    told("a new one", Destroyer.new(name: "d").destroy.to_s)
    owner = made("e")
    told("delete", owner.delete.to_s)
    told("its parts", part("e1"))
  end

  def self.leaves
    owner = made("f")
    found = owner.parts.find_by(name: "f1")
    owner.parts.delete(found)
    told("delete one", found.destroyed?.to_s + " " + Names.of(found.destroyer_id) + ", " + part("f1"))
    owner.parts.clear
    told("clear", part("f2"))
    owner = made("g")
    kept = Part.find_by(name: "g2")
    owner.parts = [kept]
    told("replace", part("g1") + ", " + part("g2"))
    owner.parts.delete_all
    told("delete_all", part("g2"))
  end

  def self.single
    owner = Destroyer.create!(name: "h")
    Names.give(owner.id, "O-h")
    one = owner.create_badge(name: "h1")
    Names.give(one.id, "B-h1")
    two = Badge.new(name: "h2")
    Names.give(two.id, "B-h2")
    owner.badge = two
    told("another badge", badge("h1") + ", " + one.destroyed?.to_s)
    owner.badge = nil
    told("no badge", badge("h2"))
    three = Badge.new(name: "h3")
    Names.give(three.id, "B-h3")
    owner.badge = three
    owner = Destroyer.find(owner.id)
    told("destroy", owner.destroy.to_s + " " + owner.errors.full_messages.join("; "))
    told("its badge", badge("h3"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its badge", badge("h3"))
  end
end

# == app/models/deleter_steps.rb
class DeleterSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    owner = Deleter.create!(name: name)
    Names.give(owner.id, "O-" + name)
    %w[1 2].each do |number|
      part = Part.create!(name: name + number, deleter: owner)
      Names.give(part.id, "P-" + name + number)
    end
    Deleter.find(owner.id)
  end

  def self.part(name)
    found = Part.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.deleter_id)
  end

  def self.destroys
    owner = made("a")
    told("destroy", owner.destroy.to_s + " " + owner.destroyed?.to_s + " " + owner.errors.full_messages.join("; "))
    told("its parts", part("a1") + ", " + part("a2"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its parts", part("a1") + ", " + part("a2"))
  end

  def self.destroys_loaded
    owner = made("b")
    first = owner.parts.to_a.first
    told("destroy when loaded", owner.destroy.to_s + " " + first.destroyed?.to_s + " " + Names.of(first.deleter_id))
  rescue Mongoid::Errors::DeleteRestriction
    told("raises", "when loaded")
  end

  def self.without
    empty = Deleter.create!(name: "c")
    Names.give(empty.id, "O-c")
    told("with none", Deleter.find(empty.id).destroy.to_s)
    told("a new one", Deleter.new(name: "d").destroy.to_s)
    owner = made("e")
    told("delete", owner.delete.to_s)
    told("its parts", part("e1"))
  end

  def self.leaves
    owner = made("f")
    found = owner.parts.find_by(name: "f1")
    owner.parts.delete(found)
    told("delete one", found.destroyed?.to_s + " " + Names.of(found.deleter_id) + ", " + part("f1"))
    owner.parts.clear
    told("clear", part("f2"))
    owner = made("g")
    kept = Part.find_by(name: "g2")
    owner.parts = [kept]
    told("replace", part("g1") + ", " + part("g2"))
    owner.parts.delete_all
    told("delete_all", part("g2"))
  end

  def self.single
    owner = Deleter.create!(name: "h")
    Names.give(owner.id, "O-h")
    one = owner.create_badge(name: "h1")
    Names.give(one.id, "B-h1")
    begin
      owner.badge = nil
    rescue NoMethodError => e
      told("no badge", e.message.lines.first.to_s.strip)
    end
    owner = Deleter.find(owner.id)
    told("destroy", owner.destroy.to_s)
    told("its badge", Badge.where(name: "h1").count.to_s)
  end
end

# == app/models/nullifier_steps.rb
class NullifierSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    owner = Nullifier.create!(name: name)
    Names.give(owner.id, "O-" + name)
    %w[1 2].each do |number|
      part = Part.create!(name: name + number, nullifier: owner)
      Names.give(part.id, "P-" + name + number)
    end
    Nullifier.find(owner.id)
  end

  def self.part(name)
    found = Part.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.nullifier_id)
  end

  def self.badge(name)
    found = Badge.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.nullifier_id)
  end

  def self.destroys
    owner = made("a")
    told("destroy", owner.destroy.to_s + " " + owner.destroyed?.to_s + " " + owner.errors.full_messages.join("; "))
    told("its parts", part("a1") + ", " + part("a2"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its parts", part("a1") + ", " + part("a2"))
  end

  def self.destroys_loaded
    owner = made("b")
    first = owner.parts.to_a.first
    told("destroy when loaded", owner.destroy.to_s + " " + first.destroyed?.to_s + " " + Names.of(first.nullifier_id))
  rescue Mongoid::Errors::DeleteRestriction
    told("raises", "when loaded")
  end

  def self.without
    empty = Nullifier.create!(name: "c")
    Names.give(empty.id, "O-c")
    told("with none", Nullifier.find(empty.id).destroy.to_s)
    told("a new one", Nullifier.new(name: "d").destroy.to_s)
    owner = made("e")
    told("delete", owner.delete.to_s)
    told("its parts", part("e1"))
  end

  def self.leaves
    owner = made("f")
    found = owner.parts.find_by(name: "f1")
    owner.parts.delete(found)
    told("delete one", found.destroyed?.to_s + " " + Names.of(found.nullifier_id) + ", " + part("f1"))
    owner.parts.clear
    told("clear", part("f2"))
    owner = made("g")
    kept = Part.find_by(name: "g2")
    owner.parts = [kept]
    told("replace", part("g1") + ", " + part("g2"))
    owner.parts.delete_all
    told("delete_all", part("g2"))
  end

  def self.single
    owner = Nullifier.create!(name: "h")
    Names.give(owner.id, "O-h")
    one = owner.create_badge(name: "h1")
    Names.give(one.id, "B-h1")
    two = Badge.new(name: "h2")
    Names.give(two.id, "B-h2")
    owner.badge = two
    told("another badge", badge("h1") + ", " + one.destroyed?.to_s)
    owner.badge = nil
    told("no badge", badge("h2"))
    three = Badge.new(name: "h3")
    Names.give(three.id, "B-h3")
    owner.badge = three
    owner = Nullifier.find(owner.id)
    told("destroy", owner.destroy.to_s + " " + owner.errors.full_messages.join("; "))
    told("its badge", badge("h3"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its badge", badge("h3"))
  end
end

# == app/models/refuser_steps.rb
class RefuserSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    owner = Refuser.create!(name: name)
    Names.give(owner.id, "O-" + name)
    %w[1 2].each do |number|
      part = Part.create!(name: name + number, refuser: owner)
      Names.give(part.id, "P-" + name + number)
    end
    Refuser.find(owner.id)
  end

  def self.part(name)
    found = Part.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.refuser_id)
  end

  def self.badge(name)
    found = Badge.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.refuser_id)
  end

  def self.destroys
    owner = made("a")
    told("destroy", owner.destroy.to_s + " " + owner.destroyed?.to_s + " " + owner.errors.full_messages.join("; "))
    told("its parts", part("a1") + ", " + part("a2"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its parts", part("a1") + ", " + part("a2"))
  end

  def self.destroys_loaded
    owner = made("b")
    first = owner.parts.to_a.first
    told("destroy when loaded", owner.destroy.to_s + " " + first.destroyed?.to_s + " " + Names.of(first.refuser_id))
  rescue Mongoid::Errors::DeleteRestriction
    told("raises", "when loaded")
  end

  def self.without
    empty = Refuser.create!(name: "c")
    Names.give(empty.id, "O-c")
    told("with none", Refuser.find(empty.id).destroy.to_s)
    told("a new one", Refuser.new(name: "d").destroy.to_s)
    owner = made("e")
    told("delete", owner.delete.to_s)
    told("its parts", part("e1"))
  end

  def self.leaves
    owner = made("f")
    found = owner.parts.find_by(name: "f1")
    owner.parts.delete(found)
    told("delete one", found.destroyed?.to_s + " " + Names.of(found.refuser_id) + ", " + part("f1"))
    owner.parts.clear
    told("clear", part("f2"))
    owner = made("g")
    kept = Part.find_by(name: "g2")
    owner.parts = [kept]
    told("replace", part("g1") + ", " + part("g2"))
    owner.parts.delete_all
    told("delete_all", part("g2"))
  end

  def self.single
    owner = Refuser.create!(name: "h")
    Names.give(owner.id, "O-h")
    one = owner.create_badge(name: "h1")
    Names.give(one.id, "B-h1")
    two = Badge.new(name: "h2")
    Names.give(two.id, "B-h2")
    owner.badge = two
    told("another badge", badge("h1") + ", " + one.destroyed?.to_s)
    owner.badge = nil
    told("no badge", badge("h2"))
    three = Badge.new(name: "h3")
    Names.give(three.id, "B-h3")
    owner.badge = three
    owner = Refuser.find(owner.id)
    told("destroy", owner.destroy.to_s + " " + owner.errors.full_messages.join("; "))
    told("its badge", badge("h3"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its badge", badge("h3"))
  end
end

# == app/models/raiser_steps.rb
class RaiserSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    owner = Raiser.create!(name: name)
    Names.give(owner.id, "O-" + name)
    %w[1 2].each do |number|
      part = Part.create!(name: name + number, raiser: owner)
      Names.give(part.id, "P-" + name + number)
    end
    Raiser.find(owner.id)
  end

  def self.part(name)
    found = Part.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.raiser_id)
  end

  def self.badge(name)
    found = Badge.where(name: name).first
    found.nil? ? "gone" : "kept by " + Names.of(found.raiser_id)
  end

  def self.destroys
    owner = made("a")
    told("destroy", owner.destroy.to_s + " " + owner.destroyed?.to_s + " " + owner.errors.full_messages.join("; "))
    told("its parts", part("a1") + ", " + part("a2"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its parts", part("a1") + ", " + part("a2"))
  end

  def self.destroys_loaded
    owner = made("b")
    first = owner.parts.to_a.first
    told("destroy when loaded", owner.destroy.to_s + " " + first.destroyed?.to_s + " " + Names.of(first.raiser_id))
  rescue Mongoid::Errors::DeleteRestriction
    told("raises", "when loaded")
  end

  def self.without
    empty = Raiser.create!(name: "c")
    Names.give(empty.id, "O-c")
    told("with none", Raiser.find(empty.id).destroy.to_s)
    told("a new one", Raiser.new(name: "d").destroy.to_s)
    owner = made("e")
    told("delete", owner.delete.to_s)
    told("its parts", part("e1"))
  end

  def self.leaves
    owner = made("f")
    found = owner.parts.find_by(name: "f1")
    owner.parts.delete(found)
    told("delete one", found.destroyed?.to_s + " " + Names.of(found.raiser_id) + ", " + part("f1"))
    owner.parts.clear
    told("clear", part("f2"))
    owner = made("g")
    kept = Part.find_by(name: "g2")
    owner.parts = [kept]
    told("replace", part("g1") + ", " + part("g2"))
    owner.parts.delete_all
    told("delete_all", part("g2"))
  end

  def self.single
    owner = Raiser.create!(name: "h")
    Names.give(owner.id, "O-h")
    one = owner.create_badge(name: "h1")
    Names.give(one.id, "B-h1")
    two = Badge.new(name: "h2")
    Names.give(two.id, "B-h2")
    owner.badge = two
    told("another badge", badge("h1") + ", " + one.destroyed?.to_s)
    owner.badge = nil
    told("no badge", badge("h2"))
    three = Badge.new(name: "h3")
    Names.give(three.id, "B-h3")
    owner.badge = three
    owner = Raiser.find(owner.id)
    told("destroy", owner.destroy.to_s + " " + owner.errors.full_messages.join("; "))
    told("its badge", badge("h3"))
  rescue Mongoid::Errors::DeleteRestriction => e
    told("raises", e.message.lines.map(&:strip).reject(&:empty?)[1].to_s)
    told("its badge", badge("h3"))
  end
end

# == app/models/shelf_steps.rb
class ShelfSteps
  def self.told(title, text)
    puts ("  " + title + ": " + text).rstrip
  end

  def self.made(name)
    shelf = Shelf.create!(name: name)
    Names.give(shelf.id, "S-" + name)
    %w[1 2].each do |number|
      box = Box.create!(name: name + number, shelf: shelf)
      Names.give(box.id, "X-" + name + number)
      label = Label.create!(name: name + number, box: box)
      Names.give(label.id, "L-" + name + number)
    end
    Shelf.find(shelf.id)
  end

  def self.nested
    told("destroy", made("a").destroy.to_s + " " + Box.count.to_s + " boxes, " + Label.count.to_s + " labels")
    shelf = made("b")
    label = Label.create!(name: "own", shelf: shelf)
    Names.give(label.id, "L-own")
    told("one goes before the other refuses", shelf.destroy.to_s + " " + shelf.errors.full_messages.join("; ") + ", " + Box.count.to_s + " boxes")
    begin
      shelf.destroy!
    rescue Mongoid::Errors::DocumentNotDestroyed => e
      told("destroy!", e.class.name.to_s)
    end
    told("the errors then", shelf.errors.full_messages.join("; "))
  end

  def self.stops
    crate = Crate.create!(name: "a")
    Names.give(crate.id, "C-a")
    %w[nailed loose].each do |name|
      slat = Slat.create!(name: name, crate: crate)
      Names.give(slat.id, "S-" + name)
    end
    told("one that stops", crate.destroy.to_s + " " + Slat.all.map(&:name).join(" "))
    stuck = Box.create!(name: "stuck", stuck: true)
    Names.give(stuck.id, "X-stuck")
    label = Label.create!(name: "l", box: stuck)
    Names.give(label.id, "L-l")
    told("the owner stops", stuck.destroy.to_s + " " + Label.where(name: "l").count.to_s)
  end
end

# == program
def shown(value)
  case value
  when Hash then "{" + value.map { |k, v| k.to_s + ": " + shown(v) }.join(", ") + "}"
  when Array then "[" + value.map { |v| shown(v) }.join(", ") + "]"
  when BSON::ObjectId then Names.of_text(value.to_s)
  else value.inspect
  end
end

puts "", "== destroy"
DestroyerSteps.destroys
DestroyerSteps.destroys_loaded
DestroyerSteps.without
puts "", "== leaving, destroy"
DestroyerSteps.leaves
puts "", "== a has_one, destroy"
DestroyerSteps.single
puts "", "== delete_all"
DeleterSteps.destroys
DeleterSteps.destroys_loaded
DeleterSteps.without
puts "", "== leaving, delete_all"
DeleterSteps.leaves
puts "", "== a has_one, delete_all"
DeleterSteps.single
puts "", "== nullify"
NullifierSteps.destroys
NullifierSteps.destroys_loaded
NullifierSteps.without
puts "", "== leaving, nullify"
NullifierSteps.leaves
puts "", "== a has_one, nullify"
NullifierSteps.single
puts "", "== restrict_with_error"
RefuserSteps.destroys
RefuserSteps.destroys_loaded
RefuserSteps.without
puts "", "== leaving, restrict_with_error"
RefuserSteps.leaves
puts "", "== a has_one, restrict_with_error"
RefuserSteps.single
puts "", "== restrict_with_exception"
RaiserSteps.destroys
RaiserSteps.destroys_loaded
RaiserSteps.without
puts "", "== leaving, restrict_with_exception"
RaiserSteps.leaves
puts "", "== a has_one, restrict_with_exception"
RaiserSteps.single
puts "", "== dependents of dependents"
ShelfSteps.nested
puts "", "== one that stops"
ShelfSteps.stops
